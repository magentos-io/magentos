//! Edits an agent proposes to its task's environment, and the decision of the
//! person who approves or rejects them (ADR 0017). A proposal changes nothing
//! until approved: approving applies it and raises the environment's
//! revision like any other edit, so it shows in the history.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentId, AgentPrincipal, EnvironmentChangeId, EnvironmentChangeKind, EnvironmentChangeResponse,
    EnvironmentChangeStatus, EnvironmentName, OrganizationId, ProjectId,
    ProposeEnvironmentChangeRequest, RepositoryId, SecretAccess, SecretExposure, SecretName,
    SecretScope, TaskId, UserId, VariableAccess,
};
use magentos_domain::environment::agent_environment;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    LeaseRow, StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    command::{Executed, request_hash},
    ensure_task_in_project,
    secrets::{lock_scope, scope_column, secret_event},
    verify_lease_holder,
};

const PROPOSE_SCOPE: &str = "environment_changes.propose";
const DECIDE_SCOPE: &str = "environment_changes.decide";

const CHANGE_SELECT: &str = "SELECT c.id, e.name AS environment, e.organization_id, e.user_id,
        e.project_id, e.repository_id, c.task_id, c.agent_id, c.kind, c.name, c.value,
        c.exposure, c.note, c.status, c.created_at, c.decided_at
    FROM environment_changes c JOIN environments e ON e.id = c.environment_id";

impl Store {
    /// Records an edit proposed by the agent holding the task's lease. The
    /// task's environment must let agents propose what it asks: variables
    /// with `read_write`, a secret with `write` or `read_write`.
    pub async fn propose_environment_change(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: ProposeEnvironmentChangeRequest,
        idempotency_key: &str,
    ) -> Result<EnvironmentChangeResponse, StorageError> {
        let hash = request_hash(PROPOSE_SCOPE, &(task_id, agent.agent_id, &request))?;
        self.run_command(
            PROPOSE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                ensure_task_in_project(transaction, task_id, agent.project_id).await?;
                let lease = sqlx::query_as::<_, LeaseRow>(
                    "SELECT holder_id, epoch, expires_at, holder_harness, holder_model
                     FROM leases WHERE resource_type = $1 AND resource_id = $2",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                let lease = verify_lease_holder(lease, agent.agent_id.0, request.lease_epoch)?;
                if lease.expires_at <= Utc::now() {
                    return Err(StorageError::LeaseExpired);
                }
                let (organization_id, user_id): (Option<Uuid>, Option<Uuid>) =
                    sqlx::query_as("SELECT organization_id, user_id FROM projects WHERE id = $1")
                        .bind(agent.project_id.0)
                        .fetch_optional(&mut **transaction)
                        .await?
                        .ok_or(StorageError::ProjectNotFound)?;
                let (repository_id, task_environment, repository_environment): (
                    Uuid,
                    Option<String>,
                    Option<String>,
                ) = sqlx::query_as(
                    "SELECT task.repository_id, task.environment, repository.agent_environment
                     FROM tasks task
                     JOIN repositories repository ON repository.id = task.repository_id
                     WHERE task.id = $1",
                )
                .bind(task_id.0)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::TaskNotFound)?;
                let selected = agent_environment(
                    task_environment.as_deref(),
                    repository_environment.as_deref(),
                )
                .ok_or_else(|| {
                    StorageError::AccessForbidden("the task runs with no environment".to_owned())
                })?;
                let (environment_id, variables, secrets): (Uuid, String, String) = sqlx::query_as(
                    "SELECT id, agent_variables, agent_secrets FROM environments
                         WHERE name = $1
                           AND (repository_id = $2 OR project_id = $3
                                OR organization_id = $4 OR user_id = $5)
                         ORDER BY (repository_id IS NULL), (project_id IS NULL)
                         LIMIT 1",
                )
                .bind(selected)
                .bind(repository_id)
                .bind(agent.project_id.0)
                .bind(organization_id)
                .bind(user_id)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::EnvironmentNotFound)?;
                let allowed = match request.kind {
                    EnvironmentChangeKind::SetVariable | EnvironmentChangeKind::DeleteVariable => {
                        VariableAccess::parse(&variables).is_some_and(VariableAccess::may_propose)
                    }
                    EnvironmentChangeKind::RequestSecret => {
                        SecretAccess::parse(&secrets).is_some_and(SecretAccess::may_propose)
                    }
                };
                if !allowed {
                    return Err(StorageError::AccessForbidden(format!(
                        "environment {selected} does not let agents propose this"
                    )));
                }
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO environment_changes
                         (id, environment_id, task_id, agent_id, kind, name, value, exposure, note)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                )
                .bind(id)
                .bind(environment_id)
                .bind(task_id.0)
                .bind(agent.agent_id.0)
                .bind(request.kind.as_str())
                .bind(request.name.as_str())
                .bind(request.value.as_deref())
                .bind(request.exposure.unwrap_or(SecretExposure::Harness).as_str())
                .bind(request.note.as_deref().unwrap_or_default())
                .execute(&mut **transaction)
                .await?;
                let response = load(transaction, id).await?;
                let event = secret_event(
                    response.scope,
                    "io.magentos.environment.change_proposed.v1",
                    None,
                    &response,
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The changes proposed for a scope's environments, newest first; only
    /// those still waiting when `pending_only`.
    pub async fn list_environment_changes(
        &self,
        scope: SecretScope,
        pending_only: bool,
    ) -> Result<Vec<EnvironmentChangeResponse>, StorageError> {
        self.ensure_secret_scope(scope).await?;
        sqlx::query_as::<_, ChangeRow>(&format!(
            "{CHANGE_SELECT} WHERE e.{}=$1 AND ($2 = FALSE OR c.status = 'pending')
             ORDER BY c.created_at DESC LIMIT 200",
            scope_column(scope)
        ))
        .bind(scope.id())
        .bind(pending_only)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(EnvironmentChangeResponse::try_from)
        .collect()
    }

    /// Where the environment a change targets sits, for authorization: its
    /// project and organization, or none for a user's own environment.
    /// `None` when there is no such change.
    pub async fn environment_change_location(
        &self,
        change: EnvironmentChangeId,
    ) -> Result<Option<magentos_domain::authorization::Location>, StorageError> {
        let row: Option<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT COALESCE(e.organization_id, project.organization_id,
                             repository_project.organization_id),
                    COALESCE(e.project_id, repository.project_id)
             FROM environment_changes c
             JOIN environments e ON e.id = c.environment_id
             LEFT JOIN projects project ON project.id = e.project_id
             LEFT JOIN repositories repository ON repository.id = e.repository_id
             LEFT JOIN projects repository_project ON repository_project.id = repository.project_id
             WHERE c.id = $1",
        )
        .bind(change.0)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(
            |(organization, project)| magentos_domain::authorization::Location {
                organization: organization.map(OrganizationId),
                project: project.map(ProjectId),
                agent: None,
            },
        ))
    }

    /// Approves or rejects a pending change. Approving applies it to the
    /// environment's variables and raises its revision; a requested secret is
    /// only acknowledged, for a person to set.
    pub async fn decide_environment_change(
        &self,
        change_id: EnvironmentChangeId,
        approve: bool,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<EnvironmentChangeResponse, StorageError> {
        let hash = request_hash(DECIDE_SCOPE, &(change_id, approve))?;
        self.run_command(
            DECIDE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let current =
                    sqlx::query_as::<_, ChangeRow>(&format!("{CHANGE_SELECT} WHERE c.id = $1"))
                        .bind(change_id.0)
                        .fetch_optional(&mut **transaction)
                        .await?
                        .ok_or(StorageError::EnvironmentChangeNotFound)?;
                let current = EnvironmentChangeResponse::try_from(current)?;
                lock_scope(transaction, current.scope).await?;
                let (environment_id,): (Uuid,) = sqlx::query_as(
                    "SELECT environment_id FROM environment_changes WHERE id = $1 FOR UPDATE",
                )
                .bind(change_id.0)
                .fetch_one(&mut **transaction)
                .await?;
                let status: (String,) =
                    sqlx::query_as("SELECT status FROM environment_changes WHERE id = $1")
                        .bind(change_id.0)
                        .fetch_one(&mut **transaction)
                        .await?;
                if status.0 != EnvironmentChangeStatus::Pending.as_str() {
                    return Err(StorageError::EnvironmentChangeDecided);
                }
                if approve {
                    apply(transaction, &current).await?;
                    // One bump per applied change, after the edit, so the
                    // snapshot the trigger takes holds it.
                    sqlx::query(
                        "UPDATE environments SET revision = revision + 1, updated_at = now()
                         WHERE id = $1",
                    )
                    .bind(environment_id)
                    .execute(&mut **transaction)
                    .await?;
                }
                sqlx::query(
                    "UPDATE environment_changes
                     SET status = $2, decided_by = $3, decided_at = now() WHERE id = $1",
                )
                .bind(change_id.0)
                .bind(if approve {
                    EnvironmentChangeStatus::Approved.as_str()
                } else {
                    EnvironmentChangeStatus::Rejected.as_str()
                })
                .bind(actor.map(|user| user.0))
                .execute(&mut **transaction)
                .await?;
                let response = load(transaction, change_id.0).await?;
                let event = secret_event(
                    response.scope,
                    if approve {
                        "io.magentos.environment.change_approved.v1"
                    } else {
                        "io.magentos.environment.change_rejected.v1"
                    },
                    actor,
                    &response,
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }
}

async fn load(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<EnvironmentChangeResponse, StorageError> {
    let row = sqlx::query_as::<_, ChangeRow>(&format!("{CHANGE_SELECT} WHERE c.id = $1"))
        .bind(id)
        .fetch_one(&mut **transaction)
        .await?;
    EnvironmentChangeResponse::try_from(row)
}

/// Applies an approved edit to the scope's variables.
async fn apply(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    change: &EnvironmentChangeResponse,
) -> Result<(), StorageError> {
    let column = scope_column(change.scope);
    match change.kind {
        EnvironmentChangeKind::SetVariable => {
            sqlx::query(&format!(
                "INSERT INTO variables (id, {column}, environment, name, value, exposure)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT ({column}, COALESCE(environment, ''), name)
                 WHERE {column} IS NOT NULL
                 DO UPDATE SET value = EXCLUDED.value, exposure = EXCLUDED.exposure,
                               version = variables.version + 1, updated_at = now()"
            ))
            .bind(Uuid::new_v4())
            .bind(change.scope.id())
            .bind(change.environment.as_str())
            .bind(change.name.as_str())
            .bind(change.value.as_deref().unwrap_or_default())
            .bind(change.exposure.as_str())
            .execute(&mut **transaction)
            .await?;
        }
        EnvironmentChangeKind::DeleteVariable => {
            sqlx::query(&format!(
                "DELETE FROM variables WHERE {column}=$1 AND environment=$2 AND name=$3"
            ))
            .bind(change.scope.id())
            .bind(change.environment.as_str())
            .bind(change.name.as_str())
            .execute(&mut **transaction)
            .await?;
        }
        EnvironmentChangeKind::RequestSecret => {}
    }
    Ok(())
}

#[derive(FromRow)]
struct ChangeRow {
    id: Uuid,
    environment: String,
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    task_id: Uuid,
    agent_id: Uuid,
    kind: String,
    name: String,
    value: Option<String>,
    exposure: String,
    note: String,
    status: String,
    created_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
}

impl TryFrom<ChangeRow> for EnvironmentChangeResponse {
    type Error = StorageError;

    fn try_from(row: ChangeRow) -> Result<Self, Self::Error> {
        let scope = match (
            row.organization_id,
            row.user_id,
            row.project_id,
            row.repository_id,
        ) {
            (Some(id), None, None, None) => SecretScope::Organization(OrganizationId(id)),
            (None, Some(id), None, None) => SecretScope::Owner(UserId(id)),
            (None, None, Some(id), None) => SecretScope::Project(ProjectId(id)),
            (None, None, None, Some(id)) => SecretScope::Repository(RepositoryId(id)),
            _ => return Err(StorageError::InvalidSecret),
        };
        Ok(Self {
            id: EnvironmentChangeId(row.id),
            environment: EnvironmentName::new(row.environment)
                .map_err(|_| StorageError::InvalidSecret)?,
            scope,
            task_id: TaskId(row.task_id),
            agent_id: AgentId(row.agent_id),
            kind: EnvironmentChangeKind::parse(&row.kind).ok_or(StorageError::InvalidSecret)?,
            name: SecretName::new(row.name).map_err(|_| StorageError::InvalidSecret)?,
            value: row.value,
            exposure: SecretExposure::parse(&row.exposure).ok_or(StorageError::InvalidSecret)?,
            note: row.note,
            status: EnvironmentChangeStatus::parse(&row.status)
                .ok_or(StorageError::InvalidSecret)?,
            created_at: row.created_at,
            decided_at: row.decided_at,
        })
    }
}
