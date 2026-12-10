//! Placement: each project's policy, kept in versions; what the planner
//! sees of a project; and the reservations it makes.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{
    AgentId, PlacementCost, PlacementPolicy, PlacementPolicyResponse, ProjectId,
    ReportAvailabilityRequest, RepositoryId, RunnerHostId, RunnerOffer, TASK_RESERVED, TaskId,
    TaskReservation, TaskReserved, UserId, validate_placement_policy,
};
use magentos_domain::{
    HostFacts, TaskStatus,
    planner::{HostState, ReadyTask},
    reservation,
};
use sqlx::{PgConnection, PgPool, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    command::{Audited, Executed, NewEvent, append_event, request_hash},
    dependencies::unfinished_prerequisites,
    project_exists,
};

/// Ready tasks the planner considers per project, highest priority first.
pub const PLANNED_TASKS: i64 = 500;

const PLACEMENT_POLICY_SET_SCOPE: &str = "placement_policies.set";

impl Store {
    /// Sets project `project_id`'s placement policy, as a new version unless
    /// it equals the latest one, which is then returned as it is.
    pub async fn set_placement_policy(
        &self,
        project_id: ProjectId,
        policy: PlacementPolicy,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<PlacementPolicyResponse, StorageError> {
        validate_placement_policy(&policy).map_err(StorageError::InvalidRequest)?;
        if !project_exists(&self.pool, project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        let hash = request_hash(PLACEMENT_POLICY_SET_SCOPE, &(project_id, &policy))?;
        self.run_command(
            PLACEMENT_POLICY_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                // One writer per project at a time, so versions never collide.
                sqlx::query("SELECT 1 FROM projects WHERE id = $1 FOR UPDATE")
                    .bind(project_id.0)
                    .execute(&mut **transaction)
                    .await?;
                if let Some(latest) = latest(transaction, project_id).await?
                    && latest.policy == policy
                {
                    return Ok(Executed {
                        response: latest,
                        events: Vec::new(),
                    });
                }
                let row: PolicyRow = sqlx::query_as(
                    "INSERT INTO placement_policies (project_id, version, policy, defined_by)
                     SELECT $1, COALESCE(max(version), 0) + 1, $2, $3
                     FROM placement_policies WHERE project_id = $1
                     RETURNING version, policy, defined_by, defined_at",
                )
                .bind(project_id.0)
                .bind(Json(&policy))
                .bind(actor.map(|actor| actor.0))
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response(project_id);
                let event = NewEvent::new(
                    "project",
                    project_id.0,
                    "io.magentos.project.placement_policy_set.v1",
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

    /// Project `project_id`'s latest placement policy, or the defaults as
    /// version 0 when it never set one.
    pub async fn get_placement_policy(
        &self,
        project_id: ProjectId,
    ) -> Result<PlacementPolicyResponse, StorageError> {
        if !project_exists(&self.pool, project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        let mut transaction = self.begin_read().await?;
        let found = latest(&mut transaction, project_id).await?;
        transaction.commit().await?;
        Ok(found.unwrap_or_else(|| PlacementPolicyResponse {
            project_id,
            version: 0,
            policy: PlacementPolicy::default(),
            defined_by: None,
            defined_at: None,
        }))
    }
}

async fn latest(
    connection: &mut PgConnection,
    project_id: ProjectId,
) -> Result<Option<PlacementPolicyResponse>, StorageError> {
    let row: Option<PolicyRow> = sqlx::query_as(
        "SELECT version, policy, defined_by, defined_at FROM placement_policies
         WHERE project_id = $1 ORDER BY version DESC LIMIT 1",
    )
    .bind(project_id.0)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row.map(|row| row.into_response(project_id)))
}

#[derive(sqlx::FromRow)]
struct PolicyRow {
    version: i32,
    policy: Json<PlacementPolicy>,
    defined_by: Option<Uuid>,
    defined_at: DateTime<Utc>,
}

impl PolicyRow {
    fn into_response(self, project_id: ProjectId) -> PlacementPolicyResponse {
        PlacementPolicyResponse {
            project_id,
            version: self.version,
            policy: self.policy.0,
            defined_by: self.defined_by.map(UserId),
            defined_at: Some(self.defined_at),
        }
    }
}

/// What the planner sees of a project.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementFacts {
    /// The policy in force.
    pub policy: PlacementPolicyResponse,
    /// The ready tasks, at most [`PLANNED_TASKS`].
    pub tasks: Vec<ReadyTask>,
    /// The enabled agents.
    pub agents: Vec<AgentFacts>,
    /// Their hosts; an agent without a registered host has one of its own.
    pub hosts: Vec<HostState>,
    /// When the facts were read.
    pub now: DateTime<Utc>,
}

/// An enabled agent, as the planner sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentFacts {
    /// The agent.
    pub agent: AgentId,
    /// Index of its host in [`PlacementFacts::hosts`].
    pub host: usize,
    /// Its harness.
    pub harness: Option<String>,
    /// Its model.
    pub model: Option<String>,
    /// Its tags.
    pub tags: BTreeMap<String, String>,
    /// The task it holds a live lease on.
    pub busy: Option<BusyFacts>,
    /// Whether its host's fresh report says its slot is idle.
    pub reported_idle: bool,
}

/// A live lease: what the server observed of a busy slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BusyFacts {
    /// The task.
    pub task: TaskId,
    /// Its repository.
    pub repository: RepositoryId,
    /// When the agent claimed it; unknown for leases older than the column.
    pub acquired_at: Option<DateTime<Utc>>,
}

/// A reservation the planner wants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewReservation {
    /// The task.
    pub task: TaskId,
    /// The agent.
    pub agent: AgentId,
    /// The agent's host.
    pub host: Option<RunnerHostId>,
    /// Why.
    pub cost: PlacementCost,
}

impl Store {
    /// What the planner needs of project `project_id`.
    pub async fn placement_facts(
        &self,
        project_id: ProjectId,
    ) -> Result<PlacementFacts, StorageError> {
        let policy = self.get_placement_policy(project_id).await?;
        let mut transaction = self.begin_read().await?;
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
            .fetch_one(&mut *transaction)
            .await?;
        let claimable: Vec<&str> = TaskStatus::claimable()
            .iter()
            .map(|status| status.as_str())
            .collect();
        let tasks: Vec<TaskRow> = sqlx::query_as(&format!(
            "SELECT task.id, task.repository_id, task.priority,
                    COALESCE(lease.ended_at, task.created_at) AS ready_since,
                    ARRAY(SELECT tag.key FROM resource_tags tag
                          WHERE tag.task_id = task.id ORDER BY tag.key) AS keys,
                    ARRAY(SELECT tag.value FROM resource_tags tag
                          WHERE tag.task_id = task.id ORDER BY tag.key) AS values,
                    reservation.agent_id AS reserved_for
             FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             LEFT JOIN leases lease
                    ON lease.resource_type = $3 AND lease.resource_id = task.id
             LEFT JOIN task_reservations reservation
                    ON reservation.task_id = task.id AND reservation.expires_at > now()
             WHERE repository.project_id = $1
               AND task.status = ANY($2)
               AND task.attempts < task.max_attempts
               -- An assigned task goes to its agent: nothing to plan.
               AND task.assigned_agent_id IS NULL
               AND (lease.resource_id IS NULL OR lease.expires_at <= now())
               AND NOT EXISTS ({prerequisites})
             ORDER BY task.priority DESC, task.created_at, task.id
             LIMIT $4",
            prerequisites = unfinished_prerequisites("task.id"),
        ))
        .bind(project_id.0)
        .bind(&claimable)
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(PLANNED_TASKS)
        .fetch_all(&mut *transaction)
        .await?;

        let agents: Vec<AgentRow> = sqlx::query_as(
            "SELECT agent.id, agent.host_id, agent.harness, agent.model,
                    ARRAY(SELECT tag.key FROM resource_tags tag
                          WHERE tag.agent_id = agent.id ORDER BY tag.key) AS keys,
                    ARRAY(SELECT tag.value FROM resource_tags tag
                          WHERE tag.agent_id = agent.id ORDER BY tag.key) AS values,
                    lease.resource_id AS busy_task, task.repository_id AS busy_repository,
                    lease.acquired_at
             FROM agents agent
             LEFT JOIN leases lease
                    ON lease.resource_type = $2 AND lease.holder_id = agent.id
                   AND lease.expires_at > now() AND lease.ended_at IS NULL
             LEFT JOIN tasks task ON task.id = lease.resource_id
             WHERE agent.project_id = $1 AND agent.disabled_at IS NULL
             ORDER BY agent.created_at, agent.id",
        )
        .bind(project_id.0)
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .fetch_all(&mut *transaction)
        .await?;

        let host_ids: Vec<Uuid> = agents
            .iter()
            .filter_map(|agent| agent.host_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let host_rows: Vec<HostRow> = sqlx::query_as(
            "SELECT host.id, host.hardware, host.capacity, host.software, host.offer,
                    availability.report,
                    (SELECT count(*) FROM agents agent
                     WHERE agent.host_id = host.id AND agent.disabled_at IS NULL) AS slots,
                    (SELECT count(*) FROM agents agent
                     JOIN leases lease ON lease.holder_id = agent.id
                     WHERE agent.host_id = host.id AND lease.resource_type = $3
                       AND lease.expires_at > now() AND lease.ended_at IS NULL) AS busy
             FROM runner_hosts host
             LEFT JOIN runner_host_availability availability
                    ON availability.host_id = host.id
                   AND availability.reported_at > now() - make_interval(secs => $2::bigint)
             WHERE host.id = ANY($1)",
        )
        .bind(&host_ids)
        .bind(magentos_contracts::AVAILABILITY_STALE_SECONDS)
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .fetch_all(&mut *transaction)
        .await?;

        // What the running tasks of each host, or of each agent without one,
        // hold: every project's tasks count against the same machine.
        let holders: Vec<Uuid> = agents.iter().map(|agent| agent.id).collect();
        let running: Vec<(Option<Uuid>, Uuid, String, String)> = sqlx::query_as(
            "SELECT holder.host_id, holder.id, tag.key, tag.value
             FROM leases lease
             JOIN agents holder ON holder.id = lease.holder_id
             JOIN resource_tags tag ON tag.task_id = lease.resource_id
             WHERE lease.resource_type = $1
               AND lease.expires_at > now() AND lease.ended_at IS NULL
               AND (holder.host_id = ANY($2) OR holder.id = ANY($3))
               AND (starts_with(tag.key, 'io.magentos.task.requires.')
                    OR starts_with(tag.key, 'requires.'))",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(&host_ids)
        .bind(&holders)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let mut hosts = Vec::new();
        let mut host_index = HashMap::new();
        let mut idle_agents = HashSet::new();
        for row in host_rows {
            let report = row.report.map(|report| report.0);
            if let Some(report) = &report {
                idle_agents.extend(
                    report
                        .slots
                        .iter()
                        .filter(|slot| slot.task_id.is_none())
                        .map(|slot| slot.agent_id),
                );
            }
            let tags: Vec<(String, String)> = running
                .iter()
                .filter(|(host, ..)| *host == Some(row.id))
                .map(|(_, _, key, value)| (key.clone(), value.clone()))
                .collect();
            #[expect(clippy::cast_precision_loss, reason = "a share of a few slots")]
            let load = if row.slots > 0 {
                row.busy as f64 / row.slots as f64
            } else {
                0.0
            };
            host_index.insert(row.id, hosts.len());
            hosts.push(HostState {
                id: Some(RunnerHostId(row.id)),
                facts: HostFacts {
                    hardware: row.hardware.0,
                    capacity: row.capacity.0,
                    software: row.software.0,
                },
                offer: row.offer.0,
                in_use: in_use(&tags),
                warm: report
                    .map(|report| report.warm_repositories.into_iter().collect())
                    .unwrap_or_default(),
                load: load.clamp(0.0, 1.0),
            });
        }
        let agents = agents
            .into_iter()
            .map(|row| {
                let host = match row.host_id.and_then(|id| host_index.get(&id)) {
                    Some(index) => *index,
                    None => {
                        let tags: Vec<(String, String)> = running
                            .iter()
                            .filter(|(_, holder, ..)| *holder == row.id)
                            .map(|(_, _, key, value)| (key.clone(), value.clone()))
                            .collect();
                        hosts.push(HostState {
                            in_use: in_use(&tags),
                            load: if row.busy_task.is_some() { 1.0 } else { 0.0 },
                            ..HostState::default()
                        });
                        hosts.len() - 1
                    }
                };
                AgentFacts {
                    agent: AgentId(row.id),
                    host,
                    harness: row.harness,
                    model: row.model,
                    tags: row.keys.into_iter().zip(row.values).collect(),
                    busy: row
                        .busy_task
                        .zip(row.busy_repository)
                        .map(|(task, repository)| BusyFacts {
                            task: TaskId(task),
                            repository: RepositoryId(repository),
                            acquired_at: row.acquired_at,
                        }),
                    reported_idle: idle_agents.contains(&AgentId(row.id)),
                }
            })
            .collect();
        let tasks = tasks
            .into_iter()
            .map(|row| ReadyTask {
                id: TaskId(row.id),
                repository: RepositoryId(row.repository_id),
                priority: row.priority,
                waiting_minutes: (now - row.ready_since).num_minutes().max(0),
                tags: row.keys.into_iter().zip(row.values).collect(),
                reserved_for: row.reserved_for.map(AgentId),
            })
            .collect();
        Ok(PlacementFacts {
            policy,
            tasks,
            agents,
            hosts,
            now,
        })
    }

    /// Makes `wanted` project `project_id`'s reservations under policy
    /// `policy_version`, each for `ttl`: a reservation kept for the same
    /// agent is renewed, a new or moved one is recorded with
    /// `io.magentos.task.reserved.v1`, and every other one ends. A task
    /// claimed meanwhile is left alone. Returns the reservations made or
    /// moved.
    pub async fn replace_reservations(
        &self,
        project_id: ProjectId,
        policy_version: i32,
        wanted: &[NewReservation],
        ttl: Duration,
    ) -> Result<usize, StorageError> {
        let mut transaction = self.begin_change("placement.reserve").await?;
        // One planner round per project at a time.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
            .bind(format!("io.magentos.placement:{}", project_id.0))
            .execute(&mut *transaction)
            .await?;
        let current: HashMap<Uuid, Uuid> = sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT task_id, agent_id FROM task_reservations WHERE project_id = $1",
        )
        .bind(project_id.0)
        .fetch_all(&mut *transaction)
        .await?
        .into_iter()
        .collect();
        let kept: Vec<Uuid> = wanted.iter().map(|wanted| wanted.task.0).collect();
        sqlx::query("DELETE FROM task_reservations WHERE project_id = $1 AND task_id <> ALL($2)")
            .bind(project_id.0)
            .bind(&kept)
            .execute(&mut *transaction)
            .await?;
        let mut changed = 0;
        for reservation in wanted {
            if current.get(&reservation.task.0) == Some(&reservation.agent.0) {
                sqlx::query(
                    "UPDATE task_reservations SET expires_at = now() + $2 WHERE task_id = $1",
                )
                .bind(reservation.task.0)
                .bind(ttl)
                .execute(&mut *transaction)
                .await?;
                continue;
            }
            let written = sqlx::query(
                "INSERT INTO task_reservations
                     (task_id, project_id, agent_id, host_id, policy_version, cost, expires_at)
                 SELECT $1, $2, $3, $4, $5, $6, now() + $7
                 WHERE NOT EXISTS (
                     SELECT 1 FROM leases lease
                     WHERE lease.resource_type = $8 AND lease.resource_id = $1
                       AND lease.expires_at > now() AND lease.ended_at IS NULL)
                 ON CONFLICT (task_id) DO UPDATE SET
                     agent_id = EXCLUDED.agent_id,
                     host_id = EXCLUDED.host_id,
                     policy_version = EXCLUDED.policy_version,
                     cost = EXCLUDED.cost,
                     reserved_at = now(),
                     expires_at = EXCLUDED.expires_at",
            )
            .bind(reservation.task.0)
            .bind(project_id.0)
            .bind(reservation.agent.0)
            .bind(reservation.host.map(|host| host.0))
            .bind(policy_version)
            .bind(Json(reservation.cost))
            .bind(ttl)
            .bind(TASK_LEASE_RESOURCE_TYPE)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
            if written == 0 {
                continue;
            }
            changed += 1;
            let event = NewEvent::new(
                "task",
                reservation.task.0,
                TASK_RESERVED,
                &TaskReserved {
                    task_id: reservation.task,
                    project_id,
                    agent_id: reservation.agent,
                    host_id: reservation.host,
                    policy_version,
                    cost: reservation.cost,
                },
            )?;
            append_event(&mut transaction, &event).await?;
        }
        transaction.commit().await?;
        Ok(changed)
    }

    /// The projects that have at least one enabled agent: the ones worth
    /// planning.
    pub async fn projects_with_agents(&self) -> Result<Vec<ProjectId>, StorageError> {
        Ok(sqlx::query_scalar::<_, Uuid>(
            "SELECT DISTINCT project_id FROM agents WHERE disabled_at IS NULL ORDER BY project_id",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(ProjectId)
        .collect())
    }
}

/// Task `task_id`'s live reservation.
pub(crate) async fn reservation_of(
    pool: &PgPool,
    task_id: TaskId,
) -> Result<Option<TaskReservation>, StorageError> {
    let row: Option<ReservationRow> = sqlx::query_as(
        "SELECT agent_id, host_id, policy_version, cost, reserved_at, expires_at
         FROM task_reservations WHERE task_id = $1 AND expires_at > now()",
    )
    .bind(task_id.0)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| TaskReservation {
        agent_id: AgentId(row.agent_id),
        host_id: row.host_id.map(RunnerHostId),
        policy_version: row.policy_version,
        cost: row.cost.0,
        reserved_at: row.reserved_at,
        expires_at: row.expires_at,
    }))
}

fn in_use(tags: &[(String, String)]) -> BTreeMap<String, magentos_contracts::Quantity> {
    reservation(
        &tags
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
    )
}

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: Uuid,
    repository_id: Uuid,
    priority: i32,
    ready_since: DateTime<Utc>,
    keys: Vec<String>,
    values: Vec<String>,
    reserved_for: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct AgentRow {
    id: Uuid,
    host_id: Option<Uuid>,
    harness: Option<String>,
    model: Option<String>,
    keys: Vec<String>,
    values: Vec<String>,
    busy_task: Option<Uuid>,
    busy_repository: Option<Uuid>,
    acquired_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct HostRow {
    id: Uuid,
    hardware: Json<BTreeMap<String, String>>,
    capacity: Json<BTreeMap<String, String>>,
    software: Json<BTreeMap<String, String>>,
    offer: Json<RunnerOffer>,
    report: Option<Json<ReportAvailabilityRequest>>,
    slots: i64,
    busy: i64,
}

#[derive(sqlx::FromRow)]
struct ReservationRow {
    agent_id: Uuid,
    host_id: Option<Uuid>,
    policy_version: i32,
    cost: Json<PlacementCost>,
    reserved_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}
