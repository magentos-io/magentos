//! Splitting a task into subtasks, within the limits (see
//! `magentos_domain::limits`) and, for an agent, the duty matrix.

use magentos_contracts::{
    CreateTaskRequest, Principal, RepositoryId, SplitTaskRequest, SplitTaskResponse, SplitUsage,
    TASK_SPLIT, TaskId, TaskKind, TaskResponse, ValidationError, validate_split,
};
use magentos_domain::{limits::SubtaskMode, matrix::TASK_SPLIT as SPLIT_CAPABILITY};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE, TaskRow,
    command::{Executed, NewEvent, request_hash},
    duties::{effective_limits, effective_matrix},
    insert_task, lock_task,
};
use magentos_contracts::ScopeRef;

const TASK_SPLIT_SCOPE: &str = "tasks.split";

struct Facts {
    repository_id: Uuid,
    project_id: Uuid,
    base_sha: String,
    priority: i32,
    status: String,
    ancestors: i64,
    children: i64,
    tree_open: i64,
}

/// Repository, project, baseline, priority, status, ancestors, subtasks, and
/// open tasks in the tree.
type FactsRow = (Uuid, Uuid, String, i32, String, i64, i64, i64);
/// The holder, epoch, and expiry of a lease, and its task's parent and kind.
type HeldRow = (
    Uuid,
    i64,
    chrono::DateTime<chrono::Utc>,
    Option<Uuid>,
    String,
);

async fn facts(connection: &mut PgConnection, task: Uuid) -> Result<Facts, StorageError> {
    let row: Option<FactsRow> = sqlx::query_as(
        "WITH RECURSIVE up AS (
             SELECT id, parent_task_id, 0 AS depth FROM tasks WHERE id = $1
             UNION ALL
             SELECT task.id, task.parent_task_id, up.depth + 1
             FROM tasks task JOIN up ON task.id = up.parent_task_id
         ), root AS (
             SELECT id FROM up ORDER BY depth DESC LIMIT 1
         ), down AS (
             SELECT id FROM root
             UNION ALL
             SELECT task.id FROM tasks task JOIN down ON task.parent_task_id = down.id
         )
         SELECT task.repository_id, repository.project_id, task.base_sha, task.priority,
                task.status,
                (SELECT max(depth) FROM up)::bigint,
                (SELECT count(*) FROM tasks child WHERE child.parent_task_id = task.id),
                (SELECT count(*) FROM tasks open
                   WHERE open.id IN (SELECT id FROM down)
                     AND open.status NOT IN ('completed', 'cancelled'))
         FROM tasks task JOIN repositories repository ON repository.id = task.repository_id
         WHERE task.id = $1",
    )
    .bind(task)
    .fetch_optional(connection)
    .await?;
    let Some((
        repository_id,
        project_id,
        base_sha,
        priority,
        status,
        ancestors,
        children,
        tree_open,
    )) = row
    else {
        return Err(StorageError::TaskNotFound);
    };
    Ok(Facts {
        repository_id,
        project_id,
        base_sha,
        priority,
        status,
        ancestors,
        children,
        tree_open,
    })
}

fn limit(message: String) -> StorageError {
    StorageError::SplitLimit(message)
}

/// Checks the split against the limits and, for an agent, the matrix, the
/// mode, and the lease; returns what it would use.
async fn check(
    connection: &mut PgConnection,
    by: &Principal,
    task: TaskId,
    request: &SplitTaskRequest,
) -> Result<(Facts, SplitUsage), StorageError> {
    let facts = facts(&mut *connection, task.0).await?;
    let (limits, revision) =
        effective_limits(&mut *connection, ScopeRef::repository(facts.repository_id)).await?;
    if matches!(facts.status.as_str(), "completed" | "cancelled") {
        return Err(StorageError::InvalidRequest(
            ValidationError::InvalidSubtask("a finished task takes no more subtasks".to_owned()),
        ));
    }
    if let Principal::Agent(agent) = by {
        if agent.project_id.0 != facts.project_id {
            return Err(StorageError::TaskNotFound);
        }
        if limits.subtasks.mode != SubtaskMode::Direct {
            return Err(StorageError::SplitForbidden(
                "agents split tasks only when the limits say `direct`; propose a split instead"
                    .to_owned(),
            ));
        }
        let duty: String = sqlx::query_scalar("SELECT duty FROM agents WHERE id = $1")
            .bind(agent.agent_id.0)
            .fetch_one(&mut *connection)
            .await?;
        let matrix =
            effective_matrix(&mut *connection, ScopeRef::project(facts.project_id)).await?;
        if !matrix.capabilities(&duty).contains(SPLIT_CAPABILITY) {
            return Err(StorageError::SplitForbidden(format!(
                "the `{duty}` duty does not hold {SPLIT_CAPABILITY}"
            )));
        }
        let (Some(planning), Some(epoch)) = (request.planning_task_id, request.lease_epoch) else {
            return Err(StorageError::SplitForbidden(
                "an agent splits a task from the plan task it holds the lease of".to_owned(),
            ));
        };
        let held: Option<HeldRow> = sqlx::query_as(
            "SELECT lease.holder_id, lease.epoch, lease.expires_at,
                        task.parent_task_id, task.kind
                 FROM leases lease JOIN tasks task ON task.id = lease.resource_id
                 WHERE lease.resource_type = $1 AND lease.resource_id = $2",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(planning.0)
        .fetch_optional(&mut *connection)
        .await?;
        let now = database_now_in(&mut *connection).await?;
        let Some((holder, held_epoch, expires, parent, kind)) = held else {
            return Err(StorageError::LeaseNotHeld);
        };
        if holder != agent.agent_id.0 || held_epoch != epoch || expires <= now {
            return Err(StorageError::LeaseNotHeld);
        }
        let kind = TaskKind::parse(&kind).unwrap_or_default();
        if !kind.is_read_only() || kind == TaskKind::Discussion {
            return Err(StorageError::SplitForbidden(
                "only the lease of a design, plan, or orchestrate task splits".to_owned(),
            ));
        }
        if planning.0 != task.0 && parent != Some(task.0) {
            return Err(StorageError::SplitForbidden(
                "the lease must be of the task being split or one of its subtasks".to_owned(),
            ));
        }
        let splits: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM events
             WHERE event_type = $1 AND payload->>'agent_id' = $2
               AND created_at > now() - interval '1 hour'",
        )
        .bind(TASK_SPLIT)
        .bind(agent.agent_id.0.to_string())
        .fetch_one(&mut *connection)
        .await?;
        if splits >= i64::from(limits.subtasks.max_splits_per_agent_hour) {
            return Err(limit(format!(
                "this agent made {splits} splits in the last hour; the limit is {}",
                limits.subtasks.max_splits_per_agent_hour
            )));
        }
    }
    let new = i64::try_from(request.subtasks.len()).unwrap_or(i64::MAX);
    let splits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events
         WHERE aggregate_type = 'task' AND aggregate_id = $1 AND event_type = $2",
    )
    .bind(task.0)
    .bind(TASK_SPLIT)
    .fetch_one(&mut *connection)
    .await?;
    if splits >= i64::from(limits.subtasks.max_splits_per_task) {
        return Err(limit(format!(
            "this task was split {splits} time(s); the limit is {}",
            limits.subtasks.max_splits_per_task
        )));
    }
    let depth = facts.ancestors + 1;
    if depth > i64::from(limits.subtasks.max_depth) {
        return Err(limit(format!(
            "the subtasks would be {depth} levels deep; the limit is {}",
            limits.subtasks.max_depth
        )));
    }
    if facts.children + new > i64::from(limits.subtasks.max_children) {
        return Err(limit(format!(
            "the task would have {} subtasks; the limit is {}",
            facts.children + new,
            limits.subtasks.max_children
        )));
    }
    if facts.tree_open + new > i64::from(limits.subtasks.max_tree) {
        return Err(limit(format!(
            "the tree would have {} open tasks; the limit is {}",
            facts.tree_open + new,
            limits.subtasks.max_tree
        )));
    }
    let usage = SplitUsage {
        children: u32::try_from(facts.children + new).unwrap_or(u32::MAX),
        max_children: limits.subtasks.max_children,
        tree: u32::try_from(facts.tree_open + new).unwrap_or(u32::MAX),
        max_tree: limits.subtasks.max_tree,
        depth: u32::try_from(depth).unwrap_or(u32::MAX),
        max_depth: limits.subtasks.max_depth,
        limits_revision: revision,
    };
    Ok((facts, usage))
}

async fn database_now_in(
    connection: &mut PgConnection,
) -> Result<chrono::DateTime<chrono::Utc>, StorageError> {
    Ok(sqlx::query_scalar("SELECT now()")
        .fetch_one(connection)
        .await?)
}

impl Store {
    /// Splits a task into subtasks, or, with `dry_run`, says whether it
    /// could and how it would stand against the limits. The subtasks keep
    /// the parent's repository and baseline, never outrank it, and inherit
    /// its requirement tags, so splitting never lets work escape a rule.
    pub async fn split_task(
        &self,
        by: &Principal,
        task_id: TaskId,
        request: SplitTaskRequest,
        idempotency_key: &str,
    ) -> Result<SplitTaskResponse, StorageError> {
        validate_split(&request).map_err(StorageError::InvalidRequest)?;
        if request.dry_run {
            let mut connection = self.pool.acquire().await?;
            let (_, usage) = check(&mut connection, by, task_id, &request).await?;
            let parent = self.task_response(task_id).await?;
            return Ok(SplitTaskResponse {
                parent,
                children: Vec::new(),
                dry_run: true,
                usage,
            });
        }
        let hash = request_hash(TASK_SPLIT_SCOPE, &(task_id, &request, by.actor_id()))?;
        let by = *by;
        self.run_command(
            TASK_SPLIT_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                lock_task(transaction, task_id).await?;
                let (facts, usage) = check(transaction, &by, task_id, &request).await?;
                let mut children: Vec<TaskResponse> = Vec::new();
                let mut events = Vec::new();
                for spec in &request.subtasks {
                    let priority = spec.priority.map_or(facts.priority, |p| p.min(facts.priority));
                    let (child, event) = insert_task(
                        transaction,
                        CreateTaskRequest {
                            repository_id: RepositoryId(facts.repository_id),
                            title: spec.title.clone(),
                            base_sha: facts.base_sha.clone(),
                            description: spec.description.clone(),
                            priority: Some(priority),
                            external_link: None,
                            assigned_agent_id: None,
                            kind: None,
                            environment: None,
                            parent_task_id: Some(task_id),
                        },
                    )
                    .await?;
                    sqlx::query(
                        "INSERT INTO resource_tags (id, task_id, key, value)
                         SELECT gen_random_uuid(), $2, key, value FROM resource_tags
                         WHERE task_id = $1
                           AND (starts_with(key, 'io.magentos.task.requires.')
                                OR starts_with(key, 'io.magentos.task.excludes.')
                                OR starts_with(key, 'requires.'))",
                    )
                    .bind(task_id.0)
                    .bind(child.id.0)
                    .execute(&mut **transaction)
                    .await?;
                    for dependency in &spec.depends_on {
                        let earlier = &children[*dependency as usize];
                        sqlx::query(
                            "INSERT INTO task_dependencies (task_id, depends_on_task_id)
                             VALUES ($1, $2)",
                        )
                        .bind(child.id.0)
                        .bind(earlier.id.0)
                        .execute(&mut **transaction)
                        .await?;
                    }
                    events.push(event);
                    children.push(child);
                }
                // A plan task under the task ends with the split it made: its
                // lease ends and it completes, so the runner is done.
                if let (Principal::Agent(_), Some(planning)) = (&by, request.planning_task_id)
                    && planning != task_id
                {
                    sqlx::query(
                        "UPDATE leases SET expires_at = LEAST(expires_at, now()),
                             ended_at = COALESCE(ended_at, now()),
                             ending = COALESCE(ending, 'released')
                         WHERE resource_type = $1 AND resource_id = $2",
                    )
                    .bind(TASK_LEASE_RESOURCE_TYPE)
                    .bind(planning.0)
                    .execute(&mut **transaction)
                    .await?;
                    sqlx::query(
                        "UPDATE tasks SET status = 'completed', version = version + 1
                         WHERE id = $1 AND kind = 'plan'",
                    )
                    .bind(planning.0)
                    .execute(&mut **transaction)
                    .await?;
                }
                let parent = parent_in(transaction, task_id).await?;
                events.push(NewEvent::new(
                    "task",
                    task_id.0,
                    TASK_SPLIT,
                    &serde_json::json!({
                        "task_id": task_id,
                        "children": children.iter().map(|child| child.id).collect::<Vec<_>>(),
                        "agent_id": match by { Principal::Agent(agent) => Some(agent.agent_id.0), _ => None },
                        "actor": by.acting_user(),
                        "reason": request.reason,
                        "limits_revision": usage.limits_revision,
                    }),
                )?);
                Ok(Executed {
                    response: SplitTaskResponse {
                        parent,
                        children,
                        dry_run: false,
                        usage,
                    },
                    events,
                })
            },
        )
        .await
    }

    async fn task_response(&self, task_id: TaskId) -> Result<TaskResponse, StorageError> {
        let mut connection = self.pool.acquire().await?;
        let row = sqlx::query_as::<_, TaskRow>(
            "SELECT id, repository_id, title, base_sha, status, version, created_at,
                    attempts, max_attempts, description, priority,
                    assigned_agent_id, kind, parent_task_id
             FROM tasks WHERE id = $1",
        )
        .bind(task_id.0)
        .fetch_optional(&mut *connection)
        .await?
        .ok_or(StorageError::TaskNotFound)?;
        Ok(TaskResponse::from(row))
    }
}

async fn parent_in(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    task_id: TaskId,
) -> Result<TaskResponse, StorageError> {
    let row = sqlx::query_as::<_, TaskRow>(
        "SELECT id, repository_id, title, base_sha, status, version, created_at,
                attempts, max_attempts, description, priority,
                assigned_agent_id, kind, parent_task_id
         FROM tasks WHERE id = $1",
    )
    .bind(task_id.0)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(TaskResponse::from(row))
}

const TASK_NEEDS_SPLIT_SCOPE: &str = "tasks.needs_split";

impl Store {
    /// The limits that apply at a repository, as a document, and the revision
    /// of the narrowest document among them.
    pub async fn effective_limits(
        &self,
        repository: RepositoryId,
    ) -> Result<(serde_json::Value, i64), StorageError> {
        let mut connection = self.pool.acquire().await?;
        let (limits, revision) =
            effective_limits(&mut connection, ScopeRef::repository(repository.0)).await?;
        Ok((limits.to_document(), revision))
    }

    /// A runner says a task is too big: when the limits allow agents to split
    /// and the numbers pass the detection thresholds, makes a plan task under
    /// the task, for a planner, and says so. Otherwise it makes nothing and
    /// the work goes on.
    pub async fn request_split(
        &self,
        agent: magentos_contracts::AgentPrincipal,
        task_id: TaskId,
        request: magentos_contracts::NeedsSplitRequest,
        idempotency_key: &str,
    ) -> Result<magentos_contracts::NeedsSplitResponse, StorageError> {
        magentos_contracts::validate_needs_split(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(TASK_NEEDS_SPLIT_SCOPE, &(task_id, agent.agent_id, &request))?;
        self.run_command(
            TASK_NEEDS_SPLIT_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                crate::ensure_task_in_project(transaction, task_id, agent.project_id).await?;
                lock_task(transaction, task_id).await?;
                let held: Option<(Uuid, i64, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
                    "SELECT holder_id, epoch, expires_at FROM leases
                     WHERE resource_type = $1 AND resource_id = $2",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                let now = database_now_in(transaction).await?;
                match held {
                    Some((holder, epoch, expires))
                        if holder == agent.agent_id.0
                            && epoch == request.lease_epoch
                            && expires > now => {}
                    _ => return Err(StorageError::LeaseNotHeld),
                }
                let facts = facts(transaction, task_id.0).await?;
                let (limits, revision) =
                    effective_limits(transaction, ScopeRef::repository(facts.repository_id))
                        .await?;
                let over = request.files > limits.detection.max_files
                    || request.lines > limits.detection.max_lines
                    || request.top_level_dirs > limits.detection.max_top_level_dirs;
                let allowed = limits.detection.enabled
                    && limits.subtasks.mode != SubtaskMode::Off
                    && facts.ancestors < i64::from(limits.subtasks.max_depth)
                    && over;
                let already: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM tasks
                     WHERE parent_task_id = $1 AND kind = 'plan'
                       AND status NOT IN ('completed', 'cancelled')",
                )
                .bind(task_id.0)
                .fetch_one(&mut **transaction)
                .await?;
                if !allowed || already > 0 {
                    return Ok(Executed {
                        response: magentos_contracts::NeedsSplitResponse { plan_task: None },
                        events: Vec::new(),
                    });
                }
                let title = task_title(transaction, task_id).await?;
                let (plan, created) = insert_task(
                    transaction,
                    CreateTaskRequest {
                        repository_id: RepositoryId(facts.repository_id),
                        title: format!("Split: {title}"),
                        base_sha: facts.base_sha.clone(),
                        description: Some(format!(
                            "{}\n\nThe change touches {} files and {} lines across {} top-level \
                             directories; the limits are {}, {} and {}.",
                            request.reason,
                            request.files,
                            request.lines,
                            request.top_level_dirs,
                            limits.detection.max_files,
                            limits.detection.max_lines,
                            limits.detection.max_top_level_dirs
                        )),
                        priority: Some(facts.priority),
                        external_link: None,
                        assigned_agent_id: None,
                        kind: Some(TaskKind::Plan),
                        environment: None,
                        parent_task_id: Some(task_id),
                    },
                )
                .await?;
                sqlx::query(
                    "INSERT INTO resource_tags (id, task_id, key, value) VALUES ($1, $2, $3, '')",
                )
                .bind(Uuid::new_v4())
                .bind(plan.id.0)
                .bind(format!(
                    "io.magentos.task.requires.label.duty.{}",
                    magentos_contracts::DUTY_PLANNER
                ))
                .execute(&mut **transaction)
                .await?;
                let requested = NewEvent::new(
                    "task",
                    task_id.0,
                    magentos_contracts::TASK_SPLIT_REQUESTED,
                    &serde_json::json!({
                        "task_id": task_id,
                        "plan_task_id": plan.id,
                        "agent_id": agent.agent_id,
                        "files": request.files,
                        "lines": request.lines,
                        "top_level_dirs": request.top_level_dirs,
                        "limits_revision": revision,
                    }),
                )?;
                Ok(Executed {
                    response: magentos_contracts::NeedsSplitResponse {
                        plan_task: Some(plan),
                    },
                    events: vec![created, requested],
                })
            },
        )
        .await
    }
}

async fn task_title(
    connection: &mut PgConnection,
    task_id: TaskId,
) -> Result<String, StorageError> {
    Ok(sqlx::query_scalar("SELECT title FROM tasks WHERE id = $1")
        .bind(task_id.0)
        .fetch_one(connection)
        .await?)
}
