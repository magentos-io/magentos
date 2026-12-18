//! Task dependencies: a task waits for the tasks it depends on to complete
//! before an agent may claim it. The graph stays acyclic within a project.

use magentos_contracts::{
    ListDependenciesQuery, ListDependenciesResponse, TaskDependencyResponse, TaskId, TaskResponse,
    UserId,
};
use magentos_domain::TaskStatus;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_DESCRIPTION_EXCERPT, TaskRow,
    command::{Audited, Executed, NewEvent, request_hash},
};

const DEPENDENCY_ADD_SCOPE: &str = "tasks.depend";
const DEPENDENCY_REMOVE_SCOPE: &str = "tasks.undepend";
/// Most dependencies one listing returns.
const DEPENDENCY_LIMIT: i64 = 1000;

impl Store {
    /// Makes `task_id` wait on `depends_on`, both tasks of one project.
    pub async fn add_dependency(
        &self,
        task_id: TaskId,
        depends_on: TaskId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TaskDependencyResponse, StorageError> {
        if task_id == depends_on {
            return Err(StorageError::DependencyCycle);
        }
        let hash = request_hash(DEPENDENCY_ADD_SCOPE, &(task_id, depends_on, actor))?;
        self.run_command(
            DEPENDENCY_ADD_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let projects: Vec<(Uuid, Uuid)> = sqlx::query_as(
                    "SELECT task.id, repository.project_id
                     FROM tasks task JOIN repositories repository
                       ON repository.id = task.repository_id
                     WHERE task.id = ANY($1)",
                )
                .bind([task_id.0, depends_on.0])
                .fetch_all(&mut **transaction)
                .await?;
                let [(_, project), (_, other)] = projects.as_slice() else {
                    return Err(StorageError::TaskNotFound);
                };
                if project != other {
                    return Err(StorageError::DependencyAcrossProjects);
                }
                // Two additions that each close half of a cycle must not both
                // pass the check: one project's additions run one at a time.
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                    .bind(format!("io.magentos.task_dependencies:{project}"))
                    .execute(&mut **transaction)
                    .await?;
                let cycle: bool = sqlx::query_scalar(
                    "WITH RECURSIVE reached(id) AS (
                         SELECT depends_on_task_id FROM task_dependencies WHERE task_id = $1
                         UNION
                         SELECT dependency.depends_on_task_id
                         FROM task_dependencies dependency
                         JOIN reached ON dependency.task_id = reached.id
                     )
                     SELECT EXISTS (SELECT 1 FROM reached WHERE id = $2)",
                )
                .bind(depends_on.0)
                .bind(task_id.0)
                .fetch_one(&mut **transaction)
                .await?;
                if cycle {
                    return Err(StorageError::DependencyCycle);
                }
                let added = sqlx::query(
                    "INSERT INTO task_dependencies (task_id, depends_on_task_id)
                     VALUES ($1, $2) ON CONFLICT DO NOTHING",
                )
                .bind(task_id.0)
                .bind(depends_on.0)
                .execute(&mut **transaction)
                .await?
                .rows_affected()
                    > 0;
                let response = TaskDependencyResponse {
                    task_id,
                    depends_on_task_id: depends_on,
                };
                let events = if added {
                    vec![NewEvent::new(
                        "task",
                        task_id.0,
                        "io.magentos.task.dependency_added.v1",
                        &Audited::new(actor, &response),
                    )?]
                } else {
                    Vec::new()
                };
                Ok(Executed { response, events })
            },
        )
        .await
    }

    /// Stops `task_id` waiting on `depends_on`.
    pub async fn remove_dependency(
        &self,
        task_id: TaskId,
        depends_on: TaskId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TaskDependencyResponse, StorageError> {
        let hash = request_hash(DEPENDENCY_REMOVE_SCOPE, &(task_id, depends_on, actor))?;
        self.run_command(
            DEPENDENCY_REMOVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let removed = sqlx::query(
                    "DELETE FROM task_dependencies WHERE task_id = $1 AND depends_on_task_id = $2",
                )
                .bind(task_id.0)
                .bind(depends_on.0)
                .execute(&mut **transaction)
                .await?
                .rows_affected();
                if removed == 0 {
                    return Err(StorageError::DependencyNotFound);
                }
                let response = TaskDependencyResponse {
                    task_id,
                    depends_on_task_id: depends_on,
                };
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    "io.magentos.task.dependency_removed.v1",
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

    /// The dependencies between the tasks of a project or repository, and
    /// every task they name.
    pub async fn list_dependencies(
        &self,
        query: &ListDependenciesQuery,
    ) -> Result<ListDependenciesResponse, StorageError> {
        let edges: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT dependency.task_id, dependency.depends_on_task_id
             FROM task_dependencies dependency
             JOIN tasks task ON task.id = dependency.task_id
             JOIN repositories repository ON repository.id = task.repository_id
             WHERE ($1::uuid IS NULL OR repository.project_id = $1)
               AND ($2::uuid IS NULL OR task.repository_id = $2)
             ORDER BY dependency.task_id, dependency.depends_on_task_id
             LIMIT $3",
        )
        .bind(query.project_id.map(|id| id.0))
        .bind(query.repository_id.map(|id| id.0))
        .bind(DEPENDENCY_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        let mut ids: Vec<Uuid> = edges.iter().flat_map(|(a, b)| [*a, *b]).collect();
        ids.sort_unstable();
        ids.dedup();
        let tasks = sqlx::query_as::<_, TaskRow>(&format!(
            "SELECT id, repository_id, title, base_sha, status, version, created_at,
                    attempts, max_attempts, {TASK_DESCRIPTION_EXCERPT}, priority,
                    assigned_agent_id, kind, parent_task_id
             FROM tasks WHERE id = ANY($1) ORDER BY created_at, id",
        ))
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;
        Ok(ListDependenciesResponse {
            dependencies: edges
                .into_iter()
                .map(|(task, depends_on)| TaskDependencyResponse {
                    task_id: TaskId(task),
                    depends_on_task_id: TaskId(depends_on),
                })
                .collect(),
            tasks: tasks.into_iter().map(TaskResponse::from).collect(),
        })
    }
}

/// A query that returns a row for each prerequisite of the task `{task}`
/// that has not completed: the one definition of a task that waits, shared by
/// the claim check and the `tasks/next` pick so they cannot drift apart.
///
/// `{task}` is an SQL expression for the task's ID, such as `$1` or `task.id`.
pub(crate) fn unfinished_prerequisites(task: &str) -> String {
    format!(
        "SELECT 1 FROM task_dependencies dependency
         JOIN tasks prerequisite ON prerequisite.id = dependency.depends_on_task_id
         WHERE dependency.task_id = {task} AND prerequisite.status <> '{completed}'
         UNION ALL
         SELECT 1 FROM tasks subtask
         WHERE subtask.parent_task_id = {task}
           AND subtask.status NOT IN ('{completed}', '{cancelled}')",
        completed = TaskStatus::Completed.as_str(),
        cancelled = TaskStatus::Cancelled.as_str(),
    )
}

/// Whether a task depends on a task that has not completed.
pub(crate) async fn waits(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT EXISTS ({})",
        unfinished_prerequisites("$1")
    ))
    .bind(task_id.0)
    .fetch_one(&mut **transaction)
    .await?)
}
