//! Claiming the next task for an agent: the server picks it, so concurrent
//! agents never queue behind each other on the same row.

use magentos_contracts::{
    AgentPrincipal, ClaimTaskResponse, ClaimedTask, NextTaskRequest, NextTaskResponse,
    RepositoryId, TaskId,
};
use magentos_domain::{REQUIREMENT_TAG_PREFIX, TaskStatus};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE, claim_locked,
    command::{Executed, request_hash},
    dependencies::unfinished_prerequisites,
};

const TASK_NEXT_SCOPE: &str = "tasks.next";

impl Store {
    /// Claims the first task eligible for `agent`, in priority order, and
    /// returns its lease with the task's detail; `claimed` is `None` when no
    /// task is eligible.
    ///
    /// The eligibility rules and the order are those of
    /// `magentos_domain::requirements_met` and its module. Rows locked by a
    /// concurrent pick are skipped, and the chosen task still goes through
    /// every check of [`Store::claim_task`]. Only the lease is the stored
    /// outcome: a replay returns the same lease, with the task read again.
    pub async fn next_task(
        &self,
        agent: AgentPrincipal,
        request: NextTaskRequest,
        idempotency_key: &str,
    ) -> Result<NextTaskResponse, StorageError> {
        if request.requested_lease_seconds == Some(0) {
            return Err(StorageError::InvalidLeaseDuration);
        }

        let hash = request_hash(TASK_NEXT_SCOPE, &(agent.agent_id, &request))?;
        let lease: Option<ClaimTaskResponse> = self
            .run_command(
                TASK_NEXT_SCOPE,
                idempotency_key,
                &hash,
                200,
                async |transaction| {
                    let mut refused = Vec::new();
                    while let Some(task_id) =
                        pick(transaction, agent, request.repository_id, &refused).await?
                    {
                        match claim_locked(
                            transaction,
                            task_id,
                            agent,
                            request.requested_lease_seconds,
                        )
                        .await
                        {
                            Ok((response, event)) => {
                                return Ok(Executed {
                                    response: Some(response),
                                    events: vec![event],
                                });
                            }
                            // The pick read the leases and prerequisites before
                            // it locked the row: a concurrent claim committed
                            // meanwhile is seen only by the claim's own checks.
                            Err(
                                StorageError::TaskAlreadyClaimed
                                | StorageError::TaskNotClaimable
                                | StorageError::TaskWaitsOnDependencies
                                | StorageError::RetryBudgetExhausted,
                            ) => refused.push(task_id.0),
                            Err(error) => return Err(error),
                        }
                    }
                    Ok(Executed {
                        response: None,
                        events: Vec::new(),
                    })
                },
            )
            .await?;

        let Some(lease) = lease else {
            return Ok(NextTaskResponse { claimed: None });
        };
        let task = self.get_task(lease.task_id, Some(agent.project_id)).await?;
        Ok(NextTaskResponse {
            claimed: Some(ClaimedTask { lease, task }),
        })
    }
}

/// Locks and returns the first task eligible for `agent`, in `repository_id`
/// when set, skipping the rows another transaction holds and the tasks in
/// `refused`.
async fn pick(
    transaction: &mut Transaction<'_, Postgres>,
    agent: AgentPrincipal,
    repository_id: Option<RepositoryId>,
    refused: &[Uuid],
) -> Result<Option<TaskId>, StorageError> {
    let claimable: Vec<&str> = TaskStatus::claimable()
        .iter()
        .map(|status| status.as_str())
        .collect();
    let id = sqlx::query_scalar::<_, Uuid>(&format!(
        "SELECT task.id FROM tasks task
         JOIN repositories repository ON repository.id = task.repository_id
         WHERE repository.project_id = $1
           AND task.status = ANY($2)
           AND task.attempts < task.max_attempts
           AND task.id <> ALL($3)
           AND ($7::uuid IS NULL OR task.repository_id = $7)
           AND NOT EXISTS (
               SELECT 1 FROM leases lease
               WHERE lease.resource_type = $4 AND lease.resource_id = task.id
                 AND lease.expires_at > now()
           )
           AND NOT EXISTS ({prerequisites})
           AND NOT EXISTS (
               SELECT 1 FROM resource_tags requirement
               WHERE requirement.task_id = task.id
                 AND starts_with(requirement.key, $5)
                 AND NOT EXISTS (
                     SELECT 1 FROM resource_tags offer
                     WHERE offer.agent_id = $6 AND offer.key = requirement.key
                       AND (requirement.value = '' OR offer.value = requirement.value)
                 )
           )
         ORDER BY task.priority DESC, task.created_at, task.id
         LIMIT 1
         FOR UPDATE OF task SKIP LOCKED",
        prerequisites = unfinished_prerequisites("task.id"),
    ))
    .bind(agent.project_id.0)
    .bind(claimable)
    .bind(refused)
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(REQUIREMENT_TAG_PREFIX)
    .bind(agent.agent_id.0)
    .bind(repository_id.map(|id| id.0))
    .fetch_optional(&mut **transaction)
    .await?;
    Ok(id.map(TaskId))
}
