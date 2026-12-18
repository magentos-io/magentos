//! What the Inventory's kinds (skills, instructions) share in storage: the
//! hash of a body, the lease check of a task's reader, and whether an
//! assignment's target belongs to an organisation.

use chrono::Utc;
use magentos_contracts::{AgentPrincipal, TaskId};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    LeaseRow, StorageError, TASK_LEASE_RESOURCE_TYPE, ensure_task_in_project, verify_lease_holder,
};

/// SHA-256 of a body, in hex.
pub fn content_hash(body: &str) -> String {
    format!("{:x}", Sha256::digest(body.as_bytes()))
}

/// The nodes a task belongs to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TaskScopes {
    pub(crate) organization_id: Uuid,
    pub(crate) project_id: Uuid,
    pub(crate) repository_id: Uuid,
    pub(crate) agent_id: Uuid,
}

/// The nodes of a task whose lease `agent` holds at `lease_epoch`, unexpired.
pub(crate) async fn held_task(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    agent: AgentPrincipal,
    lease_epoch: i64,
) -> Result<TaskScopes, StorageError> {
    ensure_task_in_project(transaction, task_id, agent.project_id).await?;
    let connection: &mut PgConnection = transaction;
    let lease = sqlx::query_as::<_, LeaseRow>(
        "SELECT holder_id, epoch, expires_at, holder_harness, holder_model FROM leases
         WHERE resource_type = $1 AND resource_id = $2",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(task_id.0)
    .fetch_optional(&mut *connection)
    .await?;
    let lease = verify_lease_holder(lease, agent.agent_id.0, lease_epoch)?;
    if lease.expires_at <= Utc::now() {
        return Err(StorageError::LeaseExpired);
    }
    let (repository_id, organization_id): (Uuid, Uuid) = sqlx::query_as(
        "SELECT task.repository_id, project.organization_id
         FROM tasks task
         JOIN repositories repository ON repository.id = task.repository_id
         JOIN projects project ON project.id = repository.project_id
         WHERE task.id = $1",
    )
    .bind(task_id.0)
    .fetch_one(&mut *connection)
    .await?;
    Ok(TaskScopes {
        organization_id,
        project_id: agent.project_id.0,
        repository_id,
        agent_id: agent.agent_id.0,
    })
}

/// Whether the node `scope_id` of kind `scope` (`organization`, `project`,
/// `repository`, or `agent`) exists in the organisation.
pub(crate) async fn target_in_organization(
    connection: &mut PgConnection,
    scope: &str,
    scope_id: Uuid,
    organization_id: Uuid,
) -> Result<bool, StorageError> {
    let query = match scope {
        "organization" => "SELECT $1 = $2 AND EXISTS(SELECT 1 FROM organizations WHERE id = $2)",
        "project" => "SELECT EXISTS(SELECT 1 FROM projects WHERE id = $1 AND organization_id = $2)",
        "repository" => {
            "SELECT EXISTS(SELECT 1 FROM repositories r JOIN projects p ON p.id = r.project_id
                           WHERE r.id = $1 AND p.organization_id = $2)"
        }
        "agent" => {
            "SELECT EXISTS(SELECT 1 FROM agents a JOIN projects p ON p.id = a.project_id
                           WHERE a.id = $1 AND p.organization_id = $2)"
        }
        _ => return Ok(false),
    };
    Ok(sqlx::query_scalar(query)
        .bind(scope_id)
        .bind(organization_id)
        .fetch_one(&mut *connection)
        .await?)
}
