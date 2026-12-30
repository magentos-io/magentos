//! The loop an attempt runs: resolved from the loop documents that apply to
//! the task's repository and pinned to the lease epoch, so editing a loop
//! never changes an attempt in flight.

use magentos_contracts::{DocumentKind, DocumentStatus, LoopPin, ScopeRef, TaskId};
use std::collections::{BTreeMap, BTreeSet};

use magentos_domain::{
    loop_def::{self, Advice, Features, Loop, LoopRules, Selection, sample_choice, select_loop},
    versioning::Rules,
};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    access::chain_in,
    command::{NewEvent, append_event},
    versioned::head_in,
};

/// The loop called `name` that applies at `scope`: an outer scope's locked
/// document wins, otherwise the nearest scope's, otherwise the built-in loop.
/// `None` when no loop has that name.
async fn resolve_loop(
    connection: &mut PgConnection,
    scope: ScopeRef,
    name: &str,
) -> Result<Option<LoopPin>, StorageError> {
    let chain = chain_in(connection, scope).await?;
    let mut found: Option<LoopPin> = None;
    for candidate in chain.0 {
        let Some(head) = head_in(connection, DocumentKind::Loop, candidate, name).await? else {
            continue;
        };
        if head.status != DocumentStatus::Approved || LoopRules.validate(&head.document).is_err() {
            continue;
        }
        let pin = LoopPin {
            name: name.to_owned(),
            scope: Some(candidate.scope.as_str().to_owned()),
            revision: head.revision,
            document: head.document,
            reasons: Vec::new(),
        };
        if head.enforced {
            return Ok(Some(pin));
        }
        found = Some(pin);
    }
    if found.is_some() {
        return Ok(found);
    }
    Ok(loop_def::built_in()
        .into_iter()
        .find(|(builtin, _, _)| *builtin == name)
        .map(|(_, _, def)| LoopPin {
            name: name.to_owned(),
            scope: None,
            revision: 0,
            document: def.to_document(),
            reasons: Vec::new(),
        }))
}

impl Store {
    /// Pins the loop of the attempt `task` makes under `lease_epoch`, and
    /// returns it. The loop is the one the `selection` document of the
    /// repository's scopes picks for the task, else `standard`. Asked again,
    /// it returns what was pinned, whatever the documents say by now.
    pub async fn pin_loop(
        &self,
        task: TaskId,
        lease_epoch: i64,
        advice: &[Advice],
        seed: u64,
    ) -> Result<LoopPin, StorageError> {
        let mut transaction = self.begin_change("loops.pin").await?;
        if let Some(pin) = pinned_in(&mut transaction, task, lease_epoch).await? {
            return Ok(pin);
        }
        let (repository, kind, priority, description): (Uuid, String, i32, String) =
            sqlx::query_as(
                "SELECT repository_id, kind, priority, description FROM tasks WHERE id = $1",
            )
            .bind(task.0)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(StorageError::TaskNotFound)?;
        let tags: Vec<String> =
            sqlx::query_scalar("SELECT key FROM resource_tags WHERE task_id = $1 ORDER BY key")
                .bind(task.0)
                .fetch_all(&mut *transaction)
                .await?;
        let features = Features {
            kind,
            tags,
            description_chars: description.chars().count(),
            priority,
        };
        let pin = choose_in(&mut transaction, repository, &features, advice, seed).await?;
        sqlx::query(
            "INSERT INTO attempt_loops
                 (task_id, lease_epoch, loop_name, loop_scope, loop_revision, loop, reasons)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(task.0)
        .bind(lease_epoch)
        .bind(&pin.name)
        .bind(&pin.scope)
        .bind(pin.revision)
        .bind(Json(&pin.document))
        .bind(Json(&pin.reasons))
        .execute(&mut *transaction)
        .await?;
        let event = NewEvent::new(
            "task",
            task.0,
            magentos_contracts::TASK_LOOP_SELECTED,
            &serde_json::json!({
                "task_id": task,
                "lease_epoch": lease_epoch,
                "loop": pin.name,
                "scope": pin.scope,
                "revision": pin.revision,
                "reasons": pin.reasons,
                "features": features,
            }),
        )?;
        append_event(&mut transaction, &event).await?;
        transaction.commit().await?;
        Ok(pin)
    }

    /// The loop a task with `features` would get in `repository` by the rules
    /// alone: nothing is written, and analytics is not asked.
    pub async fn preview_loop(
        &self,
        repository: Uuid,
        features: &Features,
    ) -> Result<LoopPin, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM repositories WHERE id = $1")
            .bind(repository)
            .fetch_optional(&mut *connection)
            .await?;
        exists.ok_or(StorageError::RepositoryNotFound)?;
        choose_in(&mut connection, repository, features, &[], 0).await
    }

    /// The loop pinned to an attempt, if one was.
    pub async fn pinned_loop(
        &self,
        task: TaskId,
        lease_epoch: i64,
    ) -> Result<Option<LoopPin>, StorageError> {
        let mut connection = self.pool.acquire().await?;
        pinned_in(&mut connection, task, lease_epoch).await
    }
}

/// The loop the selection of a repository's scopes gives a task with
/// `features`, sampled among `advice`, with the reasons.
async fn choose_in(
    connection: &mut PgConnection,
    repository: Uuid,
    features: &Features,
    advice: &[Advice],
    seed: u64,
) -> Result<LoopPin, StorageError> {
    let scope = ScopeRef::repository(repository);
    let selection = resolve_loop(connection, scope, SELECTION)
        .await?
        .and_then(|pin| serde_json::from_value::<Selection>(pin.document).ok());
    // Which of the loops the selection names exist.
    let mut available = BTreeSet::new();
    let mut names: BTreeSet<String> = selection
        .iter()
        .flat_map(|selection| selection.names().into_iter().map(str::to_owned))
        .collect();
    names.insert(loop_def::STANDARD.to_owned());
    names.extend(advice.iter().map(|entry| entry.name.clone()));
    let mut resolved = BTreeMap::new();
    for name in names {
        if let Some(pin) = resolve_loop(connection, scope, &name).await?
            && Loop::from_document(&pin.document).is_some()
        {
            available.insert(name.clone());
            resolved.insert(name, pin);
        }
    }
    let choice = select_loop(features, selection.as_ref(), |name| {
        available.contains(name)
    });
    let choice = sample_choice(
        choice,
        selection.as_ref(),
        advice,
        |name| available.contains(name),
        seed,
    );
    let mut pin = resolved.remove(&choice.name).unwrap_or_else(|| LoopPin {
        name: loop_def::STANDARD.to_owned(),
        scope: None,
        revision: 0,
        document: Loop::standard(1, true).to_document(),
        reasons: Vec::new(),
    });
    pin.reasons = choice.reasons;
    Ok(pin)
}

/// The name of the document that says which loop a task gets.
const SELECTION: &str = "selection";

type PinRow = (
    String,
    Option<String>,
    i64,
    Json<serde_json::Value>,
    Json<Vec<String>>,
);

async fn pinned_in(
    connection: &mut PgConnection,
    task: TaskId,
    lease_epoch: i64,
) -> Result<Option<LoopPin>, StorageError> {
    let stored: Option<PinRow> = sqlx::query_as(
        "SELECT loop_name, loop_scope, loop_revision, loop, reasons FROM attempt_loops
         WHERE task_id = $1 AND lease_epoch = $2",
    )
    .bind(task.0)
    .bind(lease_epoch)
    .fetch_optional(connection)
    .await?;
    Ok(
        stored.map(|(name, scope, revision, document, reasons)| LoopPin {
            name,
            scope,
            revision,
            document: document.0,
            reasons: reasons.0,
        }),
    )
}

#[cfg(test)]
mod tests {
    use magentos_contracts::TaskId;

    use super::*;

    #[sqlx::test(migrator = "crate::MIGRATOR")]
    async fn an_attempt_pins_the_standard_loop_and_keeps_it(pool: sqlx::PgPool) {
        let store = Store::new(pool.clone());
        let task: Option<Uuid> = sqlx::query_scalar("SELECT id FROM tasks LIMIT 1")
            .fetch_optional(&pool)
            .await
            .unwrap();
        // A fresh database has no task: the pin needs one.
        let Some(task) = task else {
            assert!(matches!(
                store.pin_loop(TaskId(Uuid::new_v4()), 1, &[], 0).await,
                Err(StorageError::TaskNotFound)
            ));
            return;
        };
        let first = store.pin_loop(TaskId(task), 1, &[], 0).await.unwrap();
        assert_eq!(first.name, "standard");
        assert_eq!(first.revision, 0);
        assert_eq!(
            store.pin_loop(TaskId(task), 1, &[], 0).await.unwrap(),
            first
        );
    }
}
