//! PostgreSQL-backed implementations of Magentos coordination operations.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{
    ClaimTaskRequest, ClaimTaskResponse, CreateProjectRequest, CreateRepositoryRequest,
    CreateTaskRequest, ProjectId, ProjectResponse, RepositoryId, RepositoryResponse, TaskId,
    TaskResponse,
};
use magentos_domain::TaskStatus;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Row, Transaction};
use thiserror::Error;
use uuid::Uuid;

const TASK_LEASE_RESOURCE_TYPE: &str = "task";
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
    pub async fn create_project(
        &self,
        request: CreateProjectRequest,
    ) -> Result<ProjectResponse, StorageError> {
        let row = sqlx::query_as::<_, ProjectRow>(
            "INSERT INTO projects (id, name) VALUES ($1, $2) RETURNING id, name, created_at",
        )
        .bind(Uuid::new_v4())
        .bind(request.name)
        .fetch_one(&self.pool)
        .await?;

        Ok(row.into())
    }

    /// Registers a repository under an existing project.
    pub async fn create_repository(
        &self,
        request: CreateRepositoryRequest,
    ) -> Result<RepositoryResponse, StorageError> {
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
        .fetch_one(&self.pool)
        .await?;

        row.try_into()
    }

    /// Creates a ready task against an immutable Git baseline.
    pub async fn create_task(
        &self,
        request: CreateTaskRequest,
    ) -> Result<TaskResponse, StorageError> {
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
        .fetch_one(&self.pool)
        .await?;

        Ok(row.into())
    }

    /// Claims a task with a bounded lease and durable idempotency record.
    ///
    /// Repeating the same task, request, and idempotency key returns the
    /// original lease response. Reusing the key for different input is
    /// rejected, and an active lease held by another agent cannot be replaced.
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
        let mut transaction = self.pool.begin().await?;
        let status = lock_task(&mut transaction, task_id).await?;
        let request_hash = claim_request_hash(task_id, &request);
        if let Some(record) =
            find_idempotent_claim(&mut transaction, idempotency_key, &request_hash).await?
        {
            transaction.commit().await?;
            return Ok(record.response_body.0);
        }

        let now = Utc::now();
        let current_lease = current_lease(&mut transaction, task_id).await?;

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
        .execute(&mut *transaction)
        .await?;

        sqlx::query("UPDATE tasks SET status = $1, version = version + 1 WHERE id = $2")
            .bind(TaskStatus::Claimed.as_str())
            .bind(task_id.0)
            .execute(&mut *transaction)
            .await?;

        let response = ClaimTaskResponse {
            task_id,
            status: TaskStatus::Claimed.as_str().to_owned(),
            lease_epoch: epoch,
            expires_at,
        };
        let idempotency_expires_at = now + Duration::hours(24);
        sqlx::query(
            "INSERT INTO idempotency_keys
                (key, request_hash, response_status, response_body, expires_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(idempotency_key)
        .bind(request_hash)
        .bind(200_i16)
        .bind(sqlx::types::Json(response.clone()))
        .bind(idempotency_expires_at)
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;

        Ok(response)
    }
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

async fn find_idempotent_claim(
    transaction: &mut Transaction<'_, Postgres>,
    idempotency_key: &str,
    request_hash: &str,
) -> Result<Option<IdempotencyRow>, StorageError> {
    let record = sqlx::query_as::<_, IdempotencyRow>(
        "SELECT request_hash, response_body
         FROM idempotency_keys
         WHERE key = $1 AND expires_at > now()
         FOR UPDATE",
    )
    .bind(idempotency_key)
    .fetch_optional(&mut **transaction)
    .await?;

    match record {
        Some(record) if record.request_hash == request_hash => Ok(Some(record)),
        Some(_) => Err(StorageError::IdempotencyKeyReused),
        None => Ok(None),
    }
}

fn claim_request_hash(task_id: TaskId, request: &ClaimTaskRequest) -> String {
    let value = format!(
        "{}:{}:{}",
        task_id.0, request.agent_id.0, request.requested_lease_seconds
    );
    format!("{:x}", Sha256::digest(value.as_bytes()))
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

#[derive(FromRow)]
struct IdempotencyRow {
    request_hash: String,
    response_body: sqlx::types::Json<ClaimTaskResponse>,
}
