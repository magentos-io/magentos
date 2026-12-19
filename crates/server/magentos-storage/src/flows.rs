//! Running flows: a run applies a flow document to a root task, one step's
//! task at a time. A sweep advances the runs whose step ended, so nothing
//! depends on which path finished a task.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    CreateTaskRequest, DocumentKind, DocumentStatus, FLOW_BLOCKED, FLOW_FINISHED, FLOW_STARTED,
    FLOW_STEP_ADVANCED, FlowRunResponse, FlowRunStatus, Principal, RepositoryId, ScopeRef,
    StartFlowRequest, TaskId, TaskKind, ValidationError, validate_flow_name,
};
use magentos_domain::{
    flow::{Event, Flow, FlowRules, Outcome, built_in, next, step_title},
    versioning::Rules,
};
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    access::chain_in,
    command::{Audited, Executed, NewEvent, append_event, request_hash},
    duties::effective_matrix,
    insert_task,
    versioned::head_in,
};

const FLOW_START_SCOPE: &str = "flows.start";
const FLOW_APPROVE_SCOPE: &str = "flows.approve";

#[derive(FromRow)]
struct RunRow {
    id: Uuid,
    root_task_id: Uuid,
    flow_name: String,
    flow_scope: String,
    flow_scope_id: Option<Uuid>,
    flow_revision: i64,
    flow: Json<serde_json::Value>,
    step: i32,
    attempt: i32,
    status: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    current_task_id: Option<Uuid>,
}

const RUN_SELECT: &str = "SELECT run.id, run.root_task_id, run.flow_name, run.flow_scope,
        run.flow_scope_id, run.flow_revision, run.flow, run.step, run.attempt, run.status,
        run.created_at, run.updated_at,
        (SELECT task_id FROM flow_run_tasks step_task
          WHERE step_task.run_id = run.id AND step_task.step = run.step
          ORDER BY step_task.attempt DESC LIMIT 1) AS current_task_id
     FROM flow_runs run";

impl RunRow {
    fn into_response(self) -> Result<FlowRunResponse, StorageError> {
        let flow = Flow::from_document(&self.flow.0).ok_or(StorageError::DocumentNotFound)?;
        let step = usize::try_from(self.step).unwrap_or_default();
        let flow_scope = match self.flow_scope.as_str() {
            "builtin" => None,
            other => magentos_contracts::Scope::parse(other).map(|scope| {
                ScopeRef::from_key(
                    scope,
                    self.flow_scope_id
                        .unwrap_or(magentos_contracts::DEFAULT_TENANT_ID),
                )
            }),
        };
        Ok(FlowRunResponse {
            id: self.id,
            root_task_id: TaskId(self.root_task_id),
            flow: self.flow_name,
            flow_scope,
            flow_revision: self.flow_revision,
            step: u32::try_from(self.step).unwrap_or_default(),
            step_id: flow
                .steps
                .get(step)
                .map(|step| step.id.clone())
                .unwrap_or_default(),
            attempt: u32::try_from(self.attempt).unwrap_or(1),
            status: FlowRunStatus::parse(&self.status).unwrap_or(FlowRunStatus::Stopped),
            current_task_id: self.current_task_id.map(TaskId),
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

struct Root {
    repository_id: Uuid,
    project_id: Uuid,
    title: String,
    description: String,
    base_sha: String,
    priority: i32,
    status: String,
    parent: Option<Uuid>,
}

/// A root task's columns: repository, project, title, description, baseline,
/// priority, status, parent.
type RootRow = (
    Uuid,
    Uuid,
    String,
    String,
    String,
    i32,
    String,
    Option<Uuid>,
);

async fn root_in(connection: &mut PgConnection, task: Uuid) -> Result<Root, StorageError> {
    let row: Option<RootRow> = sqlx::query_as(
        "SELECT task.repository_id, repository.project_id, task.title, task.description,
                    task.base_sha, task.priority, task.status, task.parent_task_id
             FROM tasks task JOIN repositories repository ON repository.id = task.repository_id
             WHERE task.id = $1 FOR UPDATE OF task",
    )
    .bind(task)
    .fetch_optional(connection)
    .await?;
    let Some((repository_id, project_id, title, description, base_sha, priority, status, parent)) =
        row
    else {
        return Err(StorageError::TaskNotFound);
    };
    Ok(Root {
        repository_id,
        project_id,
        title,
        description,
        base_sha,
        priority,
        status,
        parent,
    })
}

/// The flow called `name` that applies at `scope`: an outer scope's locked
/// document wins, otherwise the nearest scope's, otherwise a built-in flow.
async fn resolve_flow(
    connection: &mut PgConnection,
    scope: ScopeRef,
    name: &str,
) -> Result<(Flow, Option<ScopeRef>, i64), StorageError> {
    let chain = chain_in(connection, scope).await?;
    let mut found: Option<(Flow, ScopeRef, i64)> = None;
    for candidate in chain.0 {
        let Some(head) = head_in(connection, DocumentKind::Flow, candidate, name).await? else {
            continue;
        };
        if head.status != DocumentStatus::Approved || FlowRules.validate(&head.document).is_err() {
            continue;
        }
        let Some(flow) = Flow::from_document(&head.document) else {
            continue;
        };
        // Outer first: a locked document of an outer scope ends the search.
        if head.enforced {
            return Ok((flow, Some(candidate), head.revision));
        }
        found = Some((flow, candidate, head.revision));
    }
    if let Some((flow, scope, revision)) = found {
        return Ok((flow, Some(scope), revision));
    }
    built_in()
        .into_iter()
        .find(|(builtin, _, _)| *builtin == name)
        .map(|(_, _, flow)| (flow, None, 0))
        .ok_or(StorageError::DocumentNotFound)
}

/// Verifies that every step's duty may claim its kind under the matrix as it
/// stands: a flow that does not fit fails closed.
async fn check_fits(
    connection: &mut PgConnection,
    project: Uuid,
    flow: &Flow,
) -> Result<(), StorageError> {
    let matrix = effective_matrix(connection, ScopeRef::project(project)).await?;
    for step in &flow.steps {
        let kind = TaskKind::parse(&step.kind).unwrap_or_default();
        if !matrix.kinds(&step.duty).contains(&kind) {
            return Err(StorageError::DocumentRefused(format!(
                "step `{}`: the `{}` duty cannot claim `{}` tasks under the duty matrix",
                step.id, step.duty, step.kind
            )));
        }
    }
    Ok(())
}

async fn run_in(connection: &mut PgConnection, root: Uuid) -> Result<Option<RunRow>, StorageError> {
    Ok(
        sqlx::query_as(&format!("{RUN_SELECT} WHERE run.root_task_id = $1"))
            .bind(root)
            .fetch_optional(connection)
            .await?,
    )
}

/// Creates the task of step `position`, unless a `work` step is satisfied by
/// subtasks a split already made. Returns whether a task was created.
async fn begin_step(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &RunRow,
    flow: &Flow,
    position: usize,
    attempt: i32,
    root: &Root,
    events: &mut Vec<NewEvent>,
) -> Result<(), StorageError> {
    let step = &flow.steps[position];
    let kind = TaskKind::parse(&step.kind).unwrap_or_default();
    if kind == TaskKind::Work {
        let others: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM tasks child
             WHERE child.parent_task_id = $1
               AND NOT EXISTS (SELECT 1 FROM flow_run_tasks step WHERE step.task_id = child.id)",
        )
        .bind(run.root_task_id)
        .fetch_one(&mut **transaction)
        .await?;
        if others > 0 {
            return Ok(());
        }
    }
    let (task, created) = insert_task(
        transaction,
        CreateTaskRequest {
            repository_id: RepositoryId(root.repository_id),
            title: step_title(step, &root.title),
            base_sha: root.base_sha.clone(),
            description: Some(root.description.clone()),
            priority: Some(root.priority),
            external_link: None,
            assigned_agent_id: None,
            kind: Some(kind),
            environment: None,
            parent_task_id: Some(TaskId(run.root_task_id)),
        },
    )
    .await?;
    sqlx::query("INSERT INTO resource_tags (id, task_id, key, value) VALUES ($1, $2, $3, '')")
        .bind(Uuid::new_v4())
        .bind(task.id.0)
        .bind(format!(
            "io.magentos.task.requires.label.duty.{}",
            step.duty
        ))
        .execute(&mut **transaction)
        .await?;
    sqlx::query(
        "INSERT INTO flow_run_tasks (run_id, step, attempt, task_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(run.id)
    .bind(i32::try_from(position).unwrap_or(i32::MAX))
    .bind(attempt)
    .bind(task.id.0)
    .execute(&mut **transaction)
    .await?;
    events.push(created);
    Ok(())
}

fn event(name: &'static str, run: &FlowRunResponse) -> Result<NewEvent, StorageError> {
    NewEvent::new("task", run.root_task_id.0, name, run)
}

impl Store {
    /// Runs the flow called `request.flow` on a root task: a task of its own,
    /// not a subtask, that is not finished. The flow must fit the duty matrix.
    pub async fn start_flow(
        &self,
        by: &Principal,
        task_id: TaskId,
        request: StartFlowRequest,
        idempotency_key: &str,
    ) -> Result<FlowRunResponse, StorageError> {
        validate_flow_name(&request.flow).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(FLOW_START_SCOPE, &(task_id, &request))?;
        let by = *by;
        self.run_command(
            FLOW_START_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let root = root_in(transaction, task_id.0).await?;
                if root.parent.is_some() {
                    return Err(StorageError::InvalidRequest(
                        ValidationError::InvalidSubtask(
                            "a flow runs on a task that is not a subtask".to_owned(),
                        ),
                    ));
                }
                if matches!(root.status.as_str(), "completed" | "cancelled") {
                    return Err(StorageError::InvalidRequest(
                        ValidationError::InvalidSubtask("a finished task takes no flow".to_owned()),
                    ));
                }
                if run_in(transaction, task_id.0).await?.is_some() {
                    return Err(StorageError::DocumentConflict(
                        "the task already has a flow run".to_owned(),
                    ));
                }
                let (flow, scope, revision) = resolve_flow(
                    transaction,
                    ScopeRef::repository(root.repository_id),
                    &request.flow,
                )
                .await?;
                check_fits(transaction, root.project_id, &flow).await?;
                let first = flow.steps.first().ok_or(StorageError::DocumentNotFound)?;
                let waits = first.gate == magentos_domain::flow::Gate::Approval;
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO flow_runs
                        (id, root_task_id, flow_name, flow_scope, flow_scope_id, flow_revision,
                         flow, step, attempt, status, started_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, 0, 1, $8, $9)",
                )
                .bind(id)
                .bind(task_id.0)
                .bind(&request.flow)
                .bind(scope.map_or("builtin", |scope| scope.scope.as_str()))
                .bind(scope.map(|scope| scope.key()))
                .bind(revision)
                .bind(Json(flow.to_document()))
                .bind(if waits { "waiting_approval" } else { "running" })
                .bind(by.actor_id())
                .execute(&mut **transaction)
                .await?;
                let row = run_in(transaction, task_id.0)
                    .await?
                    .ok_or(StorageError::DocumentNotFound)?;
                let mut events = Vec::new();
                if !waits {
                    begin_step(transaction, &row, &flow, 0, 1, &root, &mut events).await?;
                }
                let run = run_in(transaction, task_id.0)
                    .await?
                    .ok_or(StorageError::DocumentNotFound)?
                    .into_response()?;
                events.push(NewEvent::new(
                    "task",
                    task_id.0,
                    FLOW_STARTED,
                    &Audited::new(by.acting_user(), &run),
                )?);
                Ok(Executed {
                    response: run,
                    events,
                })
            },
        )
        .await
    }

    /// Approves the step a run waits for, which then starts.
    pub async fn approve_flow_step(
        &self,
        by: &Principal,
        task_id: TaskId,
        idempotency_key: &str,
    ) -> Result<FlowRunResponse, StorageError> {
        let hash = request_hash(FLOW_APPROVE_SCOPE, &task_id)?;
        let by = *by;
        self.run_command(
            FLOW_APPROVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let root = root_in(transaction, task_id.0).await?;
                let row = run_in(transaction, task_id.0)
                    .await?
                    .ok_or(StorageError::DocumentNotFound)?;
                if row.status != "waiting_approval" {
                    return Err(StorageError::DocumentConflict(
                        "the run waits for no approval".to_owned(),
                    ));
                }
                let flow =
                    Flow::from_document(&row.flow.0).ok_or(StorageError::DocumentNotFound)?;
                check_fits(transaction, root.project_id, &flow).await?;
                let position = usize::try_from(row.step).unwrap_or_default();
                sqlx::query(
                    "UPDATE flow_runs SET status = 'running', updated_at = now() WHERE id = $1",
                )
                .bind(row.id)
                .execute(&mut **transaction)
                .await?;
                let mut events = Vec::new();
                begin_step(
                    transaction,
                    &row,
                    &flow,
                    position,
                    row.attempt,
                    &root,
                    &mut events,
                )
                .await?;
                let run = run_in(transaction, task_id.0)
                    .await?
                    .ok_or(StorageError::DocumentNotFound)?
                    .into_response()?;
                events.push(NewEvent::new(
                    "task",
                    task_id.0,
                    FLOW_STEP_ADVANCED,
                    &Audited::new(by.acting_user(), &run),
                )?);
                Ok(Executed {
                    response: run,
                    events,
                })
            },
        )
        .await
    }

    /// The flow run of a root task.
    pub async fn get_flow_run(&self, task_id: TaskId) -> Result<FlowRunResponse, StorageError> {
        let mut connection = self.pool.acquire().await?;
        run_in(&mut connection, task_id.0)
            .await?
            .ok_or(StorageError::DocumentNotFound)?
            .into_response()
    }

    /// Advances up to `limit` runs whose step ended, returning how many moved.
    /// Every process may run it: runs another transaction holds are skipped.
    pub async fn advance_flows(&self, limit: u32) -> Result<usize, StorageError> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM flow_runs WHERE status = 'running' ORDER BY updated_at LIMIT $1",
        )
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        let mut moved = 0;
        for id in ids {
            if self.advance_flow(id).await? {
                moved += 1;
            }
        }
        Ok(moved)
    }

    async fn advance_flow(&self, run_id: Uuid) -> Result<bool, StorageError> {
        let mut transaction = self.begin_change("flows.advance").await?;
        let row: Option<RunRow> = sqlx::query_as(&format!(
            "{RUN_SELECT} WHERE run.id = $1 AND run.status = 'running'
             FOR UPDATE OF run SKIP LOCKED"
        ))
        .bind(run_id)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let flow = Flow::from_document(&row.flow.0).ok_or(StorageError::DocumentNotFound)?;
        let position = usize::try_from(row.step).unwrap_or_default();
        let event_kind = match step_result(&mut transaction, &row).await? {
            Some(event) => event,
            None => return Ok(false),
        };
        let root = root_in(&mut transaction, row.root_task_id).await?;
        let attempt = u32::try_from(row.attempt).unwrap_or(1);
        let outcome = next(&flow, position, attempt, event_kind);
        let mut events = Vec::new();
        let (status, step, new_attempt, blocked) = match outcome {
            Outcome::Start(to) => {
                let attempt = if to == position { row.attempt + 1 } else { 1 };
                if check_fits(&mut transaction, root.project_id, &flow)
                    .await
                    .is_err()
                {
                    // The flow no longer fits the duty matrix: the run stops
                    // and says so (`flow.blocked`), never starts a step that
                    // no duty could claim.
                    ("stopped", position, row.attempt, true)
                } else {
                    sqlx::query(
                        "UPDATE flow_runs SET step = $2, attempt = $3, updated_at = now()
                         WHERE id = $1",
                    )
                    .bind(row.id)
                    .bind(i32::try_from(to).unwrap_or(i32::MAX))
                    .bind(attempt)
                    .execute(&mut *transaction)
                    .await?;
                    let moved = RunRow {
                        step: i32::try_from(to).unwrap_or(i32::MAX),
                        attempt,
                        ..row
                    };
                    begin_step(
                        &mut transaction,
                        &moved,
                        &flow,
                        to,
                        attempt,
                        &root,
                        &mut events,
                    )
                    .await?;
                    ("running", to, attempt, false)
                }
            }
            Outcome::AwaitApproval(to) => ("waiting_approval", to, 1, false),
            Outcome::Finish => ("completed", position, row.attempt, false),
            Outcome::Stop => ("stopped", position, row.attempt, true),
        };
        sqlx::query(
            "UPDATE flow_runs SET status = $2, step = $3, attempt = $4, updated_at = now()
             WHERE id = $1",
        )
        .bind(run_id)
        .bind(status)
        .bind(i32::try_from(step).unwrap_or(i32::MAX))
        .bind(new_attempt)
        .execute(&mut *transaction)
        .await?;
        if status == "completed" {
            // The root completes with its subtasks, now that no step is left.
            sqlx::query(
                "UPDATE tasks SET status = 'completed', version = version + 1
                 WHERE id = $1 AND status NOT IN ('completed', 'cancelled')
                   AND NOT EXISTS (SELECT 1 FROM tasks child WHERE child.parent_task_id = $1
                                   AND child.status NOT IN ('completed', 'cancelled'))",
            )
            .bind(row.root_task_id)
            .execute(&mut *transaction)
            .await?;
        }
        let run = run_in(&mut transaction, row.root_task_id)
            .await?
            .ok_or(StorageError::DocumentNotFound)?
            .into_response()?;
        events.push(event(
            match (status, blocked) {
                (_, true) => FLOW_BLOCKED,
                ("completed", _) => FLOW_FINISHED,
                _ => FLOW_STEP_ADVANCED,
            },
            &run,
        )?);
        for event in &events {
            append_event(&mut transaction, event).await?;
        }
        transaction.commit().await?;
        Ok(true)
    }
}

/// What happened to the run's current step, or `None` while it goes on.
async fn step_result(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: &RunRow,
) -> Result<Option<Event>, StorageError> {
    if let Some(task) = run.current_task_id {
        let status: String = sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
            .bind(task)
            .fetch_one(&mut **transaction)
            .await?;
        return Ok(match status.as_str() {
            "completed" => Some(Event::Succeeded),
            "failed" | "cancelled" => Some(Event::Failed),
            _ => None,
        });
    }
    // A `work` step satisfied by subtasks someone split off: it ends with them.
    let (open, completed, failed): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status NOT IN ('completed', 'cancelled', 'failed')),
                count(*) FILTER (WHERE status = 'completed'),
                count(*) FILTER (WHERE status = 'failed')
         FROM tasks child
         WHERE child.parent_task_id = $1
           AND NOT EXISTS (SELECT 1 FROM flow_run_tasks step WHERE step.task_id = child.id)",
    )
    .bind(run.root_task_id)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(if open > 0 {
        None
    } else if failed > 0 {
        Some(Event::Failed)
    } else if completed > 0 {
        Some(Event::Succeeded)
    } else {
        None
    })
}
