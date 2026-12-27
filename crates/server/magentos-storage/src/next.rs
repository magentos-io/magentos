//! Claiming the next task for an agent: the server picks it, so concurrent
//! agents never queue behind each other on the same row.

use magentos_contracts::{
    AgentPrincipal, ClaimTaskResponse, ClaimedTask, NextTaskRequest, NextTaskResponse, RunnerOffer,
    TaskId,
};
use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use magentos_domain::{HostFacts, Offer, TaskStatus, requirements_met, reservation};
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE, claim_locked,
    command::{Executed, request_hash},
    dependencies::unfinished_prerequisites,
    duties,
};

const TASK_NEXT_SCOPE: &str = "tasks.next";

impl Store {
    /// Claims the first task eligible for `agent`, in priority order, and
    /// returns its lease with the task's detail; `claimed` is `None` when no
    /// task is eligible.
    ///
    /// The eligibility rules and the order are those of
    /// `magentos_domain::requirements_met` and its module, capacity held by
    /// the running tasks of the agent's runner host included. Rows locked by a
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
                    while let Some(task_id) = pick(transaction, agent, &request, &refused).await? {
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
        let attempt_loop = Some(self.pin_loop(lease.task_id, lease.lease_epoch).await?);
        Ok(NextTaskResponse {
            claimed: Some(ClaimedTask {
                lease,
                task,
                attempt_loop,
            }),
        })
    }
}

/// Candidates read per round of [`pick`].
const PAGE: i64 = 100;

/// Locks and returns the first task eligible for `agent` among the
/// repositories `request` asks for and the agent's runner host offers to take,
/// skipping the rows another transaction holds and the tasks in `refused`.
///
/// The tasks assigned to `agent` come first, then those the planner reserved
/// for it. Then SQL reads the other candidates in order, without the tasks
/// assigned or reserved to other agents, with every rule but the requirements,
/// and [`requirements_met`] decides those, against what the agent and its
/// runner host offer. Picks on one host take turns, so two agents never both
/// count the same free capacity.
async fn pick(
    transaction: &mut Transaction<'_, Postgres>,
    agent: AgentPrincipal,
    request: &NextTaskRequest,
    refused: &[Uuid],
) -> Result<Option<TaskId>, StorageError> {
    let (offer, offered) = offer(transaction, agent).await?;
    let kinds = duties::allowed_kinds(transaction, agent).await?;
    let repository_id = request.repository_id;
    let claimable: Vec<&str> = TaskStatus::claimable()
        .iter()
        .map(|status| status.as_str())
        .collect();
    // A person asked this agent for these: they come first, oldest first
    // within a priority. The claim checks leases and prerequisites again.
    let assigned = sqlx::query_as::<_, Candidate>(&format!(
        "SELECT task.id, task.priority, task.created_at,
                ARRAY(SELECT tag.key FROM resource_tags tag
                      WHERE tag.task_id = task.id AND ({requirement})
                      ORDER BY tag.key) AS keys,
                ARRAY(SELECT tag.value FROM resource_tags tag
                      WHERE tag.task_id = task.id AND ({requirement})
                      ORDER BY tag.key) AS values
         FROM tasks task
         JOIN repositories repository ON repository.id = task.repository_id
         WHERE task.assigned_agent_id = $1
           AND task.status = ANY($2)
           AND task.attempts < task.max_attempts
           AND task.id <> ALL($3)
           AND ($4::uuid IS NULL OR task.repository_id = $4)
           AND (NOT $5 OR ({PROXIED_REPOSITORY}))
           AND (cardinality($6::uuid[]) = 0 OR task.repository_id = ANY($6))
           AND task.kind = ANY($7)
         ORDER BY task.priority DESC, task.created_at, task.id
         LIMIT {PAGE}",
        requirement = REQUIREMENT_TAG,
    ))
    .bind(agent.agent_id.0)
    .bind(&claimable)
    .bind(refused)
    .bind(repository_id.map(|id| id.0))
    .bind(request.proxied_repositories_only)
    .bind(&offered)
    .bind(&kinds)
    .fetch_all(&mut **transaction)
    .await?;
    for candidate in &assigned {
        if let Some(task) = lock_if_eligible(transaction, candidate, &offer).await? {
            return Ok(Some(task));
        }
    }
    // The tasks the planner reserved for this agent come next, best first.
    let reserved = sqlx::query_as::<_, Candidate>(&format!(
        "SELECT task.id, task.priority, task.created_at,
                ARRAY(SELECT tag.key FROM resource_tags tag
                      WHERE tag.task_id = task.id AND ({requirement})
                      ORDER BY tag.key) AS keys,
                ARRAY(SELECT tag.value FROM resource_tags tag
                      WHERE tag.task_id = task.id AND ({requirement})
                      ORDER BY tag.key) AS values
         FROM task_reservations reservation
         JOIN tasks task ON task.id = reservation.task_id
         JOIN repositories repository ON repository.id = task.repository_id
         WHERE reservation.agent_id = $1 AND reservation.expires_at > now()
           AND (task.assigned_agent_id IS NULL OR task.assigned_agent_id = $1)
           AND task.status = ANY($2)
           AND task.attempts < task.max_attempts
           AND task.id <> ALL($3)
           AND ($4::uuid IS NULL OR task.repository_id = $4)
           AND (NOT $5 OR ({PROXIED_REPOSITORY}))
           AND (cardinality($6::uuid[]) = 0 OR task.repository_id = ANY($6))
           AND task.kind = ANY($7)
         ORDER BY task.priority DESC, (reservation.cost->>'start_delay')::float8, task.id",
        requirement = REQUIREMENT_TAG,
    ))
    .bind(agent.agent_id.0)
    .bind(&claimable)
    .bind(refused)
    .bind(repository_id.map(|id| id.0))
    .bind(request.proxied_repositories_only)
    .bind(&offered)
    .bind(&kinds)
    .fetch_all(&mut **transaction)
    .await?;
    for candidate in &reserved {
        if let Some(task) = lock_if_eligible(transaction, candidate, &offer).await? {
            return Ok(Some(task));
        }
    }
    let mut after: Option<(i32, DateTime<Utc>, Uuid)> = None;
    loop {
        let candidates = sqlx::query_as::<_, Candidate>(&format!(
            "SELECT task.id, task.priority, task.created_at,
                    ARRAY(SELECT tag.key FROM resource_tags tag
                          WHERE tag.task_id = task.id AND ({requirement})
                          ORDER BY tag.key) AS keys,
                    ARRAY(SELECT tag.value FROM resource_tags tag
                          WHERE tag.task_id = task.id AND ({requirement})
                          ORDER BY tag.key) AS values
             FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             WHERE repository.project_id = $1
               AND task.status = ANY($2)
               AND task.attempts < task.max_attempts
               AND task.id <> ALL($3)
               AND (task.assigned_agent_id IS NULL OR task.assigned_agent_id = $10)
               AND ($5::uuid IS NULL OR task.repository_id = $5)
               AND (NOT $11 OR ({PROXIED_REPOSITORY}))
               AND (cardinality($12::uuid[]) = 0 OR task.repository_id = ANY($12))
               AND task.kind = ANY($13)
               AND ($6::int IS NULL OR task.priority < $6
                    OR (task.priority = $6 AND (task.created_at, task.id) > ($7, $8)))
               AND NOT EXISTS (
                   SELECT 1 FROM leases lease
                   WHERE lease.resource_type = $4 AND lease.resource_id = task.id
                     AND lease.expires_at > now()
               )
               AND NOT EXISTS ({prerequisites})
               AND NOT EXISTS (
                   SELECT 1 FROM task_reservations reservation
                   WHERE reservation.task_id = task.id AND reservation.agent_id <> $10
                     AND reservation.expires_at > now()
               )
             ORDER BY task.priority DESC, task.created_at, task.id
             LIMIT $9",
            requirement = REQUIREMENT_TAG,
            prerequisites = unfinished_prerequisites("task.id"),
        ))
        .bind(agent.project_id.0)
        .bind(&claimable)
        .bind(refused)
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(repository_id.map(|id| id.0))
        .bind(after.map(|(priority, _, _)| priority))
        .bind(after.map(|(_, created_at, _)| created_at))
        .bind(after.map(|(_, _, id)| id))
        .bind(PAGE)
        .bind(agent.agent_id.0)
        .bind(request.proxied_repositories_only)
        .bind(&offered)
        .bind(&kinds)
        .fetch_all(&mut **transaction)
        .await?;
        let Some(last) = candidates.last() else {
            return Ok(None);
        };
        after = Some((last.priority, last.created_at, last.id));
        for candidate in &candidates {
            if let Some(task) = lock_if_eligible(transaction, candidate, &offer).await? {
                return Ok(Some(task));
            }
        }
        if i64::try_from(candidates.len()).unwrap_or(i64::MAX) < PAGE {
            return Ok(None);
        }
    }
}

/// Locks `candidate` when `offer` meets its requirements and no other
/// transaction holds it.
async fn lock_if_eligible(
    transaction: &mut Transaction<'_, Postgres>,
    candidate: &Candidate,
    offer: &Offer,
) -> Result<Option<TaskId>, StorageError> {
    if !requirements_met(&candidate.tags(), offer) {
        return Ok(None);
    }
    Ok(
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM tasks WHERE id = $1 FOR UPDATE SKIP LOCKED")
            .bind(candidate.id)
            .fetch_optional(&mut **transaction)
            .await?
            .map(TaskId),
    )
}

/// A repository the Git proxy can serve, in SQL over `repository`: Magentos
/// reaches its host through a connection, over HTTP.
const PROXIED_REPOSITORY: &str = "repository.connection_id IS NOT NULL \
                                  AND strpos(repository.git_remote_url, '://') > 0 \
                                  AND NOT starts_with(repository.git_remote_url, 'ssh://')";

/// A task tag that is a requirement, in SQL over `tag`.
const REQUIREMENT_TAG: &str = "starts_with(tag.key, 'io.magentos.task.requires.') \
                               OR starts_with(tag.key, 'io.magentos.task.excludes.') \
                               OR starts_with(tag.key, 'requires.')";

/// What `agent` offers: its capability tags over its runner host's facts,
/// less the capacity the host's running tasks hold, and the repositories the
/// host takes tasks of, empty for any. Waits for the other picks on the same
/// host.
async fn offer(
    transaction: &mut Transaction<'_, Postgres>,
    agent: AgentPrincipal,
) -> Result<(Offer, Vec<Uuid>), StorageError> {
    let host = sqlx::query_as::<_, HostRow>(
        "SELECT host.id, host.hardware, host.capacity, host.software, host.offer
         FROM agents agent JOIN runner_hosts host ON host.id = agent.host_id
         WHERE agent.id = $1",
    )
    .bind(agent.agent_id.0)
    .fetch_optional(&mut **transaction)
    .await?;
    let scope = host.as_ref().map_or(agent.agent_id.0, |host| host.id);
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(format!("io.magentos.runner_host:{scope}"))
        .execute(&mut **transaction)
        .await?;
    let mut agent_tags: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM resource_tags WHERE agent_id = $1")
            .bind(agent.agent_id.0)
            .fetch_all(&mut **transaction)
            .await?;
    // The agent's duty is a label it offers, so a flow step's task, which
    // requires its duty, goes only to agents that have it.
    let duty: String = sqlx::query_scalar("SELECT duty FROM agents WHERE id = $1")
        .bind(agent.agent_id.0)
        .fetch_optional(&mut **transaction)
        .await?
        .unwrap_or_else(magentos_contracts::default_duty);
    agent_tags.push((
        format!("io.magentos.agent.label.duty.{duty}"),
        String::new(),
    ));
    let running: Vec<(String, String)> = sqlx::query_as(&format!(
        "SELECT tag.key, tag.value
         FROM leases lease
         JOIN agents holder ON holder.id = lease.holder_id
         JOIN resource_tags tag ON tag.task_id = lease.resource_id
         WHERE lease.resource_type = $1
           AND lease.expires_at > now() AND lease.ended_at IS NULL
           AND (holder.id = $2 OR holder.host_id = $3)
           AND ({REQUIREMENT_TAG})"
    ))
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(agent.agent_id.0)
    .bind(host.as_ref().map(|host| host.id))
    .fetch_all(&mut **transaction)
    .await?;
    let in_use = reservation(
        &running
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
    );
    let offered = host.as_ref().map_or_else(Vec::new, |host| {
        host.offer.0.repositories.iter().map(|id| id.0).collect()
    });
    let facts = host.map(HostRow::facts).unwrap_or_default();
    let offer = Offer::new(
        &agent_tags
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
        &facts,
        &in_use,
    )
    .with_agent(agent.agent_id.0.to_string());
    Ok((offer, offered))
}

#[derive(sqlx::FromRow)]
struct Candidate {
    id: Uuid,
    priority: i32,
    created_at: DateTime<Utc>,
    keys: Vec<String>,
    values: Vec<String>,
}

impl Candidate {
    fn tags(&self) -> Vec<(&str, &str)> {
        self.keys
            .iter()
            .zip(&self.values)
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect()
    }
}

#[derive(sqlx::FromRow)]
struct HostRow {
    id: Uuid,
    hardware: Json<BTreeMap<String, String>>,
    capacity: Json<BTreeMap<String, String>>,
    software: Json<BTreeMap<String, String>>,
    offer: Json<RunnerOffer>,
}

impl HostRow {
    fn facts(self) -> HostFacts {
        HostFacts {
            hardware: self.hardware.0,
            capacity: self.capacity.0,
            software: self.software.0,
        }
    }
}

/// Refuses a claim of a verification task by an agent that does not match it.
///
/// Matching reads the task's tags with the same [`requirements_met`] that
/// `task_next` and the planner use, so claiming by id cannot take a test or a
/// review that picking the next task would have kept from the agent: only an
/// agent that opted in to the role takes it, on a host that has what it
/// requires, and never the change's author. Other tasks are left as they are.
pub(crate) async fn ensure_verification_matches(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    agent: AgentPrincipal,
) -> Result<(), StorageError> {
    let verifies: Option<Uuid> =
        sqlx::query_scalar("SELECT verifies_change_id FROM tasks WHERE id = $1")
            .bind(task_id.0)
            .fetch_one(&mut **transaction)
            .await?;
    if verifies.is_none() {
        return Ok(());
    }
    let (offer, _) = offer(transaction, agent).await?;
    let tags: Vec<(String, String)> =
        sqlx::query_as("SELECT key, value FROM resource_tags WHERE task_id = $1")
            .bind(task_id.0)
            .fetch_all(&mut **transaction)
            .await?;
    let tags: Vec<(&str, &str)> = tags
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    if requirements_met(&tags, &offer) {
        Ok(())
    } else {
        Err(StorageError::VerificationNotMatched)
    }
}
