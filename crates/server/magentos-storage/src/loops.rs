//! The loop an attempt runs: resolved from the loop documents that apply to
//! the task's repository and pinned to the lease epoch, so editing a loop
//! never changes an attempt in flight.

use magentos_contracts::{DocumentKind, DocumentStatus, LoopPin, ScopeRef, TaskId};
use magentos_domain::{
    loop_def::{self, Loop, LoopRules},
    versioning::Rules,
};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{StorageError, Store, access::chain_in, versioned::head_in};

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
        }))
}

impl Store {
    /// Pins the loop of the attempt `task` makes under `lease_epoch`, and
    /// returns it. Asked again, it returns what was pinned, whatever the
    /// documents say by now.
    pub async fn pin_loop(&self, task: TaskId, lease_epoch: i64) -> Result<LoopPin, StorageError> {
        let mut transaction = self.begin_change("loops.pin").await?;
        let stored: Option<(String, Option<String>, i64, Json<serde_json::Value>)> =
            sqlx::query_as(
                "SELECT loop_name, loop_scope, loop_revision, loop FROM attempt_loops
                 WHERE task_id = $1 AND lease_epoch = $2",
            )
            .bind(task.0)
            .bind(lease_epoch)
            .fetch_optional(&mut *transaction)
            .await?;
        if let Some((name, scope, revision, document)) = stored {
            return Ok(LoopPin {
                name,
                scope,
                revision,
                document: document.0,
            });
        }
        let repository: Uuid = sqlx::query_scalar("SELECT repository_id FROM tasks WHERE id = $1")
            .bind(task.0)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(StorageError::TaskNotFound)?;
        let pin = resolve_loop(
            &mut transaction,
            ScopeRef::repository(repository),
            loop_def::STANDARD,
        )
        .await?
        .unwrap_or_else(|| LoopPin {
            name: loop_def::STANDARD.to_owned(),
            scope: None,
            revision: 0,
            document: Loop::standard(1, true).to_document(),
        });
        sqlx::query(
            "INSERT INTO attempt_loops
                 (task_id, lease_epoch, loop_name, loop_scope, loop_revision, loop)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(task.0)
        .bind(lease_epoch)
        .bind(&pin.name)
        .bind(&pin.scope)
        .bind(pin.revision)
        .bind(Json(&pin.document))
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(pin)
    }

    /// The loop pinned to an attempt, if one was.
    pub async fn pinned_loop(
        &self,
        task: TaskId,
        lease_epoch: i64,
    ) -> Result<Option<LoopPin>, StorageError> {
        let stored: Option<(String, Option<String>, i64, Json<serde_json::Value>)> =
            sqlx::query_as(
                "SELECT loop_name, loop_scope, loop_revision, loop FROM attempt_loops
                 WHERE task_id = $1 AND lease_epoch = $2",
            )
            .bind(task.0)
            .bind(lease_epoch)
            .fetch_optional(&self.pool)
            .await?;
        Ok(stored.map(|(name, scope, revision, document)| LoopPin {
            name,
            scope,
            revision,
            document: document.0,
        }))
    }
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
                store.pin_loop(TaskId(Uuid::new_v4()), 1).await,
                Err(StorageError::TaskNotFound)
            ));
            return;
        };
        let first = store.pin_loop(TaskId(task), 1).await.unwrap();
        assert_eq!(first.name, "standard");
        assert_eq!(first.revision, 0);
        assert_eq!(store.pin_loop(TaskId(task), 1).await.unwrap(), first);
    }
}
