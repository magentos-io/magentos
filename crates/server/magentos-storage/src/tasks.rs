//! What a task asks for and what earlier attempts at it taught: editing its
//! title, description, and priority, and reading the history of its changes.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    ChangeId, FailedCheckResponse, TaskAttemptResponse, TaskId, TaskResponse, UpdateTaskRequest,
    UserId, validate_update_task,
};
use sqlx::{FromRow, PgExecutor};
use uuid::Uuid;

use crate::{
    StorageError, Store, TaskRow,
    command::{Audited, Executed, NewEvent, request_hash},
};

const TASK_UPDATE_SCOPE: &str = "tasks.update";

impl Store {
    /// Changes what of a task's title, description, and priority the request
    /// names, in any state: an agent holding the task reads the new text at
    /// its next `task_get`.
    pub async fn update_task(
        &self,
        task_id: TaskId,
        request: UpdateTaskRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        validate_update_task(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(TASK_UPDATE_SCOPE, &(task_id, &request))?;
        self.run_command(
            TASK_UPDATE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, TaskRow>(
                    "UPDATE tasks
                     SET title = COALESCE($2, title),
                         description = COALESCE($3, description),
                         priority = COALESCE($4, priority),
                         version = version + 1
                     WHERE id = $1
                     RETURNING id, repository_id, title, base_sha, status, version, created_at,
                               attempts, max_attempts, description, priority,
                               assigned_agent_id, kind, parent_task_id",
                )
                .bind(task_id.0)
                .bind(&request.title)
                .bind(&request.description)
                .bind(request.priority)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::TaskNotFound)?;
                let response = TaskResponse::from(row);
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    "io.magentos.task.updated.v1",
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
}

#[derive(FromRow)]
struct AttemptRow {
    id: Uuid,
    lease_epoch: i64,
    agent_model: Option<String>,
    branch: String,
    result_sha: String,
    status: String,
    created_at: DateTime<Utc>,
    outcome: Option<String>,
    failed_check_names: Vec<String>,
    failed_check_conclusions: Vec<String>,
    rejection_notes: Vec<String>,
}

/// The changes proposed for a task, oldest first, each with why it stopped.
///
/// A check failed when it completed with a conclusion other than `success`,
/// `neutral`, or `skipped`. One statement reads everything, so the entries
/// agree with each other.
pub(crate) async fn task_history(
    executor: impl PgExecutor<'_>,
    task_id: TaskId,
) -> Result<Vec<TaskAttemptResponse>, StorageError> {
    let rows = sqlx::query_as::<_, AttemptRow>(
        "WITH failed AS (
             SELECT change_id, name, COALESCE(conclusion, 'unknown') AS conclusion
             FROM change_checks
             WHERE task_id = $1 AND status = 'completed'
               AND COALESCE(conclusion, 'unknown') NOT IN ('success', 'neutral', 'skipped')
         )
         SELECT change.id, change.lease_epoch, change.agent_model, change.branch,
                change.result_sha, change.status, change.created_at,
                integration.outcome,
                ARRAY(SELECT name FROM failed
                      WHERE failed.change_id = change.id ORDER BY name)
                    AS failed_check_names,
                ARRAY(SELECT conclusion FROM failed
                      WHERE failed.change_id = change.id ORDER BY name)
                    AS failed_check_conclusions,
                ARRAY(SELECT review.note FROM change_reviews review
                      WHERE review.change_id = change.id AND review.verdict = 'rejected'
                        AND review.note IS NOT NULL
                      ORDER BY review.created_at)
                    AS rejection_notes
         FROM changes change
         LEFT JOIN change_integrations integration ON integration.change_id = change.id
         WHERE change.task_id = $1
         ORDER BY change.created_at, change.id",
    )
    .bind(task_id.0)
    .fetch_all(executor)
    .await?;
    Ok(rows.into_iter().map(TaskAttemptResponse::from).collect())
}

impl From<AttemptRow> for TaskAttemptResponse {
    fn from(row: AttemptRow) -> Self {
        Self {
            change_id: ChangeId(row.id),
            lease_epoch: row.lease_epoch,
            agent_model: row.agent_model,
            branch: row.branch,
            result_sha: row.result_sha,
            status: row.status,
            created_at: row.created_at,
            outcome: row.outcome,
            failed_checks: row
                .failed_check_names
                .into_iter()
                .zip(row.failed_check_conclusions)
                .map(|(name, conclusion)| FailedCheckResponse { name, conclusion })
                .collect(),
            rejection_notes: row.rejection_notes,
        }
    }
}
