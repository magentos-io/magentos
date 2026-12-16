//! Guardrails: each scope's rules, kept in versions.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    GUARDRAIL_EVALUATED, GuardrailEvaluated, GuardrailScope, GuardrailSet, GuardrailSetResponse,
    TaskId, UserId,
};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    organization_exists, project_exists,
};

const GUARDRAILS_SET_SCOPE: &str = "guardrail_sets.set";

impl Store {
    /// Sets the guardrails of a scope, as a new version unless the document
    /// equals the latest one, which is then returned as it is.
    pub async fn set_guardrails(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
        document: GuardrailSet,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<GuardrailSetResponse, StorageError> {
        document.validate().map_err(StorageError::InvalidRequest)?;
        self.ensure_guardrail_scope(scope, scope_id).await?;
        let hash = request_hash(GUARDRAILS_SET_SCOPE, &(scope, scope_id, &document))?;
        self.run_command(
            GUARDRAILS_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                // One writer per scope at a time, so versions never collide.
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(format!("guardrail_sets:{}:{scope_id}", scope.as_str()))
                    .execute(&mut **transaction)
                    .await?;
                if let Some(latest) = latest(transaction, scope, scope_id).await?
                    && latest.document == document
                {
                    return Ok(Executed {
                        response: latest,
                        events: Vec::new(),
                    });
                }
                let row: SetRow = sqlx::query_as(
                    "INSERT INTO guardrail_sets (scope, scope_id, version, document, defined_by)
                     SELECT $1, $2, COALESCE(max(version), 0) + 1, $3, $4
                     FROM guardrail_sets WHERE scope = $1 AND scope_id = $2
                     RETURNING version, document, defined_by, defined_at",
                )
                .bind(scope.as_str())
                .bind(scope_id)
                .bind(Json(&document))
                .bind(actor.map(|actor| actor.0))
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response(scope, scope_id);
                let event = NewEvent::new(
                    scope.as_str(),
                    scope_id,
                    "io.magentos.guardrail.set_changed.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The latest guardrails of a scope, or an empty set as version 0 when it
    /// never set any.
    pub async fn get_guardrails(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
    ) -> Result<GuardrailSetResponse, StorageError> {
        self.ensure_guardrail_scope(scope, scope_id).await?;
        let mut transaction = self.begin_read().await?;
        let found = latest(&mut transaction, scope, scope_id).await?;
        transaction.commit().await?;
        Ok(found.unwrap_or_else(|| GuardrailSetResponse {
            scope,
            scope_id,
            version: 0,
            document: GuardrailSet::default(),
            defined_by: None,
            defined_at: None,
        }))
    }

    /// The guardrails in force for a scope, widest first: its organisation's,
    /// its project's, and its repository's, as far as the scope reaches. Each
    /// is the latest version; a scope that set none is left out.
    pub async fn effective_guardrails(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
    ) -> Result<Vec<GuardrailSetResponse>, StorageError> {
        self.ensure_guardrail_scope(scope, scope_id).await?;
        let (organization_id, project_id, repository_id) = match scope {
            GuardrailScope::Organization => (Some(scope_id), None, None),
            GuardrailScope::Project => {
                let organization: Option<Uuid> =
                    sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
                        .bind(scope_id)
                        .fetch_one(&self.pool)
                        .await?;
                (organization, Some(scope_id), None)
            }
            GuardrailScope::Repository => {
                let (project_id, organization): (Uuid, Option<Uuid>) = sqlx::query_as(
                    "SELECT r.project_id, p.organization_id
                     FROM repositories r JOIN projects p ON p.id = r.project_id
                     WHERE r.id = $1",
                )
                .bind(scope_id)
                .fetch_one(&self.pool)
                .await?;
                (organization, Some(project_id), Some(scope_id))
            }
        };
        let scopes = [
            organization_id.map(|id| (GuardrailScope::Organization, id)),
            project_id.map(|id| (GuardrailScope::Project, id)),
            repository_id.map(|id| (GuardrailScope::Repository, id)),
        ];
        let mut transaction = self.begin_read().await?;
        let mut sets = Vec::new();
        for (scope, scope_id) in scopes.into_iter().flatten() {
            if let Some(found) = latest(&mut transaction, scope, scope_id).await? {
                sets.push(found);
            }
        }
        transaction.commit().await?;
        Ok(sets)
    }

    /// The guardrails in force for a task: those of its repository, its
    /// project, and its organisation.
    pub async fn task_guardrails(
        &self,
        task_id: TaskId,
    ) -> Result<Vec<GuardrailSetResponse>, StorageError> {
        let repository: Option<Uuid> =
            sqlx::query_scalar("SELECT repository_id FROM tasks WHERE id = $1")
                .bind(task_id.0)
                .fetch_optional(&self.pool)
                .await?;
        let repository = repository.ok_or(StorageError::TaskNotFound)?;
        self.effective_guardrails(GuardrailScope::Repository, repository)
            .await
    }

    /// Queues [`GUARDRAIL_EVALUATED`] for a decision. `key` names the
    /// decision (a task, a moment, a commit), so a retry queues it once.
    pub async fn record_guardrail_evaluation(
        &self,
        evaluated: GuardrailEvaluated,
        key: &str,
    ) -> Result<(), StorageError> {
        let hash = request_hash(GUARDRAIL_EVALUATED, &evaluated)?;
        let task_id = evaluated.task_id.0;
        let _: GuardrailEvaluated = self
            .run_command(GUARDRAIL_EVALUATED, key, &hash, 200, async |_transaction| {
                let event = NewEvent::new("task", task_id, GUARDRAIL_EVALUATED, &evaluated)?;
                Ok(Executed {
                    response: evaluated.clone(),
                    events: vec![event],
                })
            })
            .await?;
        Ok(())
    }

    pub(crate) async fn ensure_guardrail_scope(
        &self,
        scope: GuardrailScope,
        scope_id: Uuid,
    ) -> Result<(), StorageError> {
        match scope {
            GuardrailScope::Organization if !organization_exists(&self.pool, scope_id).await? => {
                Err(StorageError::OrganizationNotFound)
            }
            GuardrailScope::Project if !project_exists(&self.pool, scope_id).await? => {
                Err(StorageError::ProjectNotFound)
            }
            GuardrailScope::Repository => {
                let found: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM repositories WHERE id = $1)")
                        .bind(scope_id)
                        .fetch_one(&self.pool)
                        .await?;
                found.then_some(()).ok_or(StorageError::RepositoryNotFound)
            }
            _ => Ok(()),
        }
    }
}

async fn latest(
    connection: &mut PgConnection,
    scope: GuardrailScope,
    scope_id: Uuid,
) -> Result<Option<GuardrailSetResponse>, StorageError> {
    let row: Option<SetRow> = sqlx::query_as(
        "SELECT version, document, defined_by, defined_at FROM guardrail_sets
         WHERE scope = $1 AND scope_id = $2 ORDER BY version DESC LIMIT 1",
    )
    .bind(scope.as_str())
    .bind(scope_id)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row.map(|row| row.into_response(scope, scope_id)))
}

#[derive(sqlx::FromRow)]
struct SetRow {
    version: i32,
    document: Json<GuardrailSet>,
    defined_by: Option<Uuid>,
    defined_at: DateTime<Utc>,
}

impl SetRow {
    fn into_response(self, scope: GuardrailScope, scope_id: Uuid) -> GuardrailSetResponse {
        GuardrailSetResponse {
            scope,
            scope_id,
            version: self.version,
            document: self.document.0,
            defined_by: self.defined_by.map(UserId),
            defined_at: Some(self.defined_at),
        }
    }
}
