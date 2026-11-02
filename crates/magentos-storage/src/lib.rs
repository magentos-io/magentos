//! PostgreSQL-backed implementations of Magentos coordination operations.

mod command;

use chrono::{DateTime, Duration, Utc};
use command::{Executed, NewEvent, request_hash};
use magentos_contracts::{
    ClaimTaskRequest, ClaimTaskResponse, CreateProjectRequest, CreateRepositoryRequest,
    CreateTaskRequest, ProjectId, ProjectResponse, RepositoryId, RepositoryResponse, TaskId,
    TaskResponse,
};
use magentos_domain::TaskStatus;
use sqlx::{FromRow, PgPool, Postgres, Row, Transaction};
use thiserror::Error;
use uuid::Uuid;

const TASK_LEASE_RESOURCE_TYPE: &str = "task";
const PROJECT_CREATE_SCOPE: &str = "projects.create";
const REPOSITORY_CREATE_SCOPE: &str = "repositories.create";
const TASK_CREATE_SCOPE: &str = "tasks.create";
const TASK_CLAIM_SCOPE: &str = "tasks.claim";
const MAX_LEASE_DURATION_SECONDS: u32 = 300;

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
}

impl Store {
    /// Creates a store backed by the supplied PostgreSQL connection pool.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Performs a lightweight PostgreSQL query for readiness probes.
    pub async fn check_ready(&self) -> Result<(), StorageError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Persists a new project and returns its server-assigned identity.
    ///
    /// Repeating the same key and input returns the original project.
    pub async fn create_project(
        &self,
        request: CreateProjectRequest,
        idempotency_key: &str,
    ) -> Result<ProjectResponse, StorageError> {
        let hash = request_hash(PROJECT_CREATE_SCOPE, &request)?;
        self.run_command(
            PROJECT_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, ProjectRow>(
                    "INSERT INTO projects (id, name) VALUES ($1, $2)
                     RETURNING id, name, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(request.name)
                .fetch_one(&mut **transaction)
                .await?;

                let response = ProjectResponse::from(row);
                let event = NewEvent::new(
                    "project",
                    response.id.0,
                    "magentos.project.created.v1",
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

    /// Registers a repository under an existing project.
    ///
    /// Repeating the same key and input returns the original repository.
    pub async fn create_repository(
        &self,
        request: CreateRepositoryRequest,
        idempotency_key: &str,
    ) -> Result<RepositoryResponse, StorageError> {
        let hash = request_hash(REPOSITORY_CREATE_SCOPE, &request)?;
        self.run_command(
            REPOSITORY_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, RepositoryRow>(
                    "INSERT INTO repositories (id, project_id, name, git_remote_url, default_ref)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING id, project_id, name, git_remote_url, default_ref, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(request.project_id.0)
                .bind(request.name)
                .bind(request.git_remote_url.to_string())
                .bind(
                    request
                        .default_ref
                        .unwrap_or_else(|| "refs/heads/main".to_owned()),
                )
                .fetch_one(&mut **transaction)
                .await?;

                let response = RepositoryResponse::try_from(row)?;
                let event = NewEvent::new(
                    "repository",
                    response.id.0,
                    "magentos.repository.created.v1",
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

    /// Creates a ready task against an immutable Git baseline.
    ///
    /// Repeating the same key and input returns the original task.
    pub async fn create_task(
        &self,
        request: CreateTaskRequest,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        let hash = request_hash(TASK_CREATE_SCOPE, &request)?;
        self.run_command(
            TASK_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, TaskRow>(
                    "INSERT INTO tasks (id, repository_id, title, base_sha, status)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING id, repository_id, title, base_sha, status, version, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(request.repository_id.0)
                .bind(request.title)
                .bind(request.base_sha)
                .bind(TaskStatus::Ready.as_str())
                .fetch_one(&mut **transaction)
                .await?;

                let response = TaskResponse::from(row);
                let event =
                    NewEvent::new("task", response.id.0, "magentos.task.created.v1", &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Claims a task with a bounded lease and durable idempotency record.
    ///
    /// Repeating the same task, request, and idempotency key returns the
    /// original lease response. Reusing the key for different input is
    /// rejected, and an active lease held by another agent cannot be replaced.
    /// Lease expiry is evaluated against PostgreSQL time.
    pub async fn claim_task(
        &self,
        task_id: TaskId,
        request: ClaimTaskRequest,
        idempotency_key: &str,
    ) -> Result<ClaimTaskResponse, StorageError> {
        if request.requested_lease_seconds == 0 {
            return Err(StorageError::InvalidLeaseDuration);
        }

        let lease_seconds = request
            .requested_lease_seconds
            .min(MAX_LEASE_DURATION_SECONDS);
        let hash = request_hash(TASK_CLAIM_SCOPE, &(task_id, &request))?;
        self.run_command(
            TASK_CLAIM_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let status = lock_task(transaction, task_id).await?;
                let now = database_now(transaction).await?;
                let current_lease = current_lease(transaction, task_id).await?;

                if !status.can_claim() {
                    return Err(StorageError::TaskNotClaimable);
                }

                if let Some(lease) = current_lease.as_ref()
                    && lease.expires_at > now
                    && lease.holder_id != request.agent_id.0
                {
                    return Err(StorageError::TaskAlreadyClaimed);
                }

                let epoch = current_lease.map_or(1, |lease| lease.epoch + 1);
                let expires_at = now + Duration::seconds(i64::from(lease_seconds));

                sqlx::query(
                    "INSERT INTO leases (resource_type, resource_id, holder_id, epoch, expires_at)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (resource_type, resource_id) DO UPDATE
                     SET holder_id = EXCLUDED.holder_id,
                         epoch = EXCLUDED.epoch,
                         expires_at = EXCLUDED.expires_at",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .bind(request.agent_id.0)
                .bind(epoch)
                .bind(expires_at)
                .execute(&mut **transaction)
                .await?;

                sqlx::query("UPDATE tasks SET status = $1, version = version + 1 WHERE id = $2")
                    .bind(TaskStatus::Claimed.as_str())
                    .bind(task_id.0)
                    .execute(&mut **transaction)
                    .await?;

                let response = ClaimTaskResponse {
                    task_id,
                    status: TaskStatus::Claimed.as_str().to_owned(),
                    lease_epoch: epoch,
                    expires_at,
                };
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    "magentos.task.claimed.v1",
                    &serde_json::json!({
                        "task_id": task_id,
                        "agent_id": request.agent_id,
                        "lease_epoch": epoch,
                        "expires_at": expires_at,
                    }),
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

/// Reads PostgreSQL's transaction timestamp, the authority for lease expiry.
async fn database_now(
    transaction: &mut Transaction<'_, Postgres>,
) -> Result<DateTime<Utc>, StorageError> {
    Ok(sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut **transaction)
        .await?)
}

async fn lock_task(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<TaskStatus, StorageError> {
    let status = sqlx::query("SELECT status FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task_id.0)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(StorageError::TaskNotFound)?
        .get::<String, _>("status");

    TaskStatus::parse(&status).map_err(|error| StorageError::InvalidTaskState(error.to_string()))
}

async fn current_lease(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<Option<LeaseRow>, StorageError> {
    Ok(sqlx::query_as::<_, LeaseRow>(
        "SELECT holder_id, epoch, expires_at FROM leases
         WHERE resource_type = $1 AND resource_id = $2 FOR UPDATE",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(task_id.0)
    .fetch_optional(&mut **transaction)
    .await?)
}

#[derive(Debug, Error)]
pub enum StorageError {
    /// PostgreSQL rejected or failed to execute an operation.
    #[error("database operation failed")]
    Database(#[from] sqlx::Error),
    /// The requested task is absent.
    #[error("task does not exist")]
    TaskNotFound,
    /// Another agent has a current lease for the task.
    #[error("task already has an active lease")]
    TaskAlreadyClaimed,
    /// The task is in a terminal or otherwise non-claimable lifecycle state.
    #[error("task cannot be claimed in its current state")]
    TaskNotClaimable,
    /// A lease duration of zero was requested.
    #[error("requested lease duration must be greater than zero")]
    InvalidLeaseDuration,
    /// An idempotency key was reused with a different logical request.
    #[error("idempotency key was reused with a different request")]
    IdempotencyKeyReused,
    /// A persisted task status violates the domain state model.
    #[error("stored task state is invalid: {0}")]
    InvalidTaskState(String),
    /// A persisted repository remote URL could not be parsed.
    #[error("stored repository URL is invalid: {0}")]
    InvalidRepositoryUrl(#[from] url::ParseError),
    /// A command input or response could not be encoded as JSON.
    #[error("command payload could not be serialized")]
    Serialization(#[from] serde_json::Error),
}

#[derive(FromRow)]
struct ProjectRow {
    id: Uuid,
    name: String,
    created_at: DateTime<Utc>,
}

impl From<ProjectRow> for ProjectResponse {
    fn from(row: ProjectRow) -> Self {
        Self {
            id: ProjectId(row.id),
            name: row.name,
            created_at: row.created_at,
        }
    }
}

#[derive(FromRow)]
struct RepositoryRow {
    id: Uuid,
    project_id: Uuid,
    name: String,
    git_remote_url: String,
    default_ref: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<RepositoryRow> for RepositoryResponse {
    type Error = StorageError;

    fn try_from(row: RepositoryRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: RepositoryId(row.id),
            project_id: ProjectId(row.project_id),
            name: row.name,
            git_remote_url: row.git_remote_url.parse()?,
            default_ref: row.default_ref,
            created_at: row.created_at,
        })
    }
}

#[derive(FromRow)]
struct TaskRow {
    id: Uuid,
    repository_id: Uuid,
    title: String,
    base_sha: String,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
}

impl From<TaskRow> for TaskResponse {
    fn from(row: TaskRow) -> Self {
        Self {
            id: TaskId(row.id),
            repository_id: RepositoryId(row.repository_id),
            title: row.title,
            base_sha: row.base_sha,
            status: row.status,
            version: row.version,
            created_at: row.created_at,
        }
    }
}

#[derive(FromRow)]
struct LeaseRow {
    holder_id: Uuid,
    epoch: i64,
    expires_at: DateTime<Utc>,
}
