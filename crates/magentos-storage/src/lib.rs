//! PostgreSQL-backed implementations of Magentos coordination operations.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, OsRng, rand_core::RngCore},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{
    ClaimTaskRequest, ClaimTaskResponse, ConnectionAuthMethod, ConnectionId, ConnectionOwner,
    ConnectionProvider, ConnectionResponse, CreateConnectionRequest, CreateOrganizationRequest,
    CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, CreateUserRequest,
    OrganizationId, OrganizationResponse, ProjectId, ProjectOwner, ProjectResponse, RepositoryId,
    RepositoryResponse, TaskId, TaskResponse, UserId, UserResponse,
};
use magentos_domain::TaskStatus;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Row, Transaction};
use thiserror::Error;
use uuid::Uuid;

const TASK_LEASE_RESOURCE_TYPE: &str = "task";
const MAX_LEASE_DURATION_SECONDS: u32 = 300;

/// Encrypts credentials with a per-secret data key wrapped by the configured root key.
#[derive(Clone)]
pub struct SecretCipher {
    root_key: [u8; 32],
    key_version: String,
}

async fn connection_usable_by_project(
    pool: &PgPool,
    connection_id: Uuid,
    project_id: Uuid,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1
            FROM connections connection
            JOIN projects project ON project.id = $2
            WHERE connection.id = $1
              AND (
                  connection.project_id = project.id
                  OR connection.user_id = project.user_id
                  OR connection.organization_id = project.organization_id
              )
        )",
    )
    .bind(connection_id)
    .bind(project_id)
    .fetch_one(pool)
    .await?)
}

async fn organization_exists(pool: &PgPool, id: Uuid) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM organizations WHERE id = $1)")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

async fn user_exists(pool: &PgPool, id: Uuid) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = $1)")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

async fn project_exists(pool: &PgPool, id: Uuid) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = $1)")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

impl SecretCipher {
    /// Builds a cipher from the base64-encoded 32-byte root key supplied by deployment config.
    pub fn from_base64(root_key: &str, key_version: String) -> Result<Self, StorageError> {
        let decoded = STANDARD
            .decode(root_key)
            .map_err(|_| StorageError::InvalidSecretKey)?;
        let root_key: [u8; 32] = decoded
            .try_into()
            .map_err(|_| StorageError::InvalidSecretKey)?;
        Ok(Self {
            root_key,
            key_version,
        })
    }

    /// Returns the configured wrapping-key version persisted with new secrets.
    pub fn key_version(&self) -> &str {
        &self.key_version
    }

    fn encrypt(&self, plaintext: &[u8]) -> Result<EncryptedSecret, StorageError> {
        let mut data_key = [0_u8; 32];
        let mut nonce = [0_u8; 12];
        let mut wrapping_nonce = [0_u8; 12];
        OsRng.fill_bytes(&mut data_key);
        OsRng.fill_bytes(&mut nonce);
        OsRng.fill_bytes(&mut wrapping_nonce);

        let data_cipher =
            Aes256Gcm::new_from_slice(&data_key).map_err(|_| StorageError::SecretEncryption)?;
        let root_cipher = Aes256Gcm::new_from_slice(&self.root_key)
            .map_err(|_| StorageError::SecretEncryption)?;
        let ciphertext = data_cipher
            .encrypt(Nonce::from_slice(&nonce), plaintext)
            .map_err(|_| StorageError::SecretEncryption)?;
        let wrapped_key = root_cipher
            .encrypt(Nonce::from_slice(&wrapping_nonce), data_key.as_ref())
            .map_err(|_| StorageError::SecretEncryption)?;

        Ok(EncryptedSecret {
            ciphertext,
            nonce,
            wrapped_key,
            wrapping_nonce,
        })
    }

    #[cfg(test)]
    fn decrypt(&self, secret: &EncryptedSecret) -> Result<Vec<u8>, StorageError> {
        let root_cipher = Aes256Gcm::new_from_slice(&self.root_key)
            .map_err(|_| StorageError::SecretEncryption)?;
        let data_key = root_cipher
            .decrypt(
                Nonce::from_slice(&secret.wrapping_nonce),
                secret.wrapped_key.as_ref(),
            )
            .map_err(|_| StorageError::SecretEncryption)?;
        let data_cipher =
            Aes256Gcm::new_from_slice(&data_key).map_err(|_| StorageError::SecretEncryption)?;
        data_cipher
            .decrypt(Nonce::from_slice(&secret.nonce), secret.ciphertext.as_ref())
            .map_err(|_| StorageError::SecretEncryption)
    }
}

struct EncryptedSecret {
    ciphertext: Vec<u8>,
    nonce: [u8; 12],
    wrapped_key: Vec<u8>,
    wrapping_nonce: [u8; 12],
}

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
    secret_cipher: SecretCipher,
}

impl Store {
    /// Creates a store backed by the supplied PostgreSQL connection pool.
    pub fn new(pool: PgPool, secret_cipher: SecretCipher) -> Self {
        Self {
            pool,
            secret_cipher,
        }
    }

    /// Performs a lightweight PostgreSQL query for readiness probes.
    pub async fn check_ready(&self) -> Result<(), StorageError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Persists an organization that can own projects and connections.
    pub async fn create_organization(
        &self,
        request: CreateOrganizationRequest,
    ) -> Result<OrganizationResponse, StorageError> {
        let row = sqlx::query_as::<_, OrganizationRow>(
            "INSERT INTO organizations (id, name) VALUES ($1, $2)
             RETURNING id, name, created_at",
        )
        .bind(Uuid::new_v4())
        .bind(request.name)
        .fetch_one(&self.pool)
        .await?;

        Ok(row.into())
    }

    /// Persists a user that can own projects and connections.
    pub async fn create_user(
        &self,
        request: CreateUserRequest,
    ) -> Result<UserResponse, StorageError> {
        let row = sqlx::query_as::<_, UserRow>(
            "INSERT INTO users (id, name) VALUES ($1, $2)
             RETURNING id, name, created_at",
        )
        .bind(Uuid::new_v4())
        .bind(request.name)
        .fetch_one(&self.pool)
        .await?;

        Ok(row.into())
    }

    /// Persists a provider or generic Git connection and encrypts any supplied credential.
    pub async fn create_connection(
        &self,
        request: CreateConnectionRequest,
    ) -> Result<ConnectionResponse, StorageError> {
        match &request.owner {
            ConnectionOwner::User(id) => {
                if !user_exists(&self.pool, id.0).await? {
                    return Err(StorageError::UserNotFound);
                }
            }
            ConnectionOwner::Organization(id) => {
                if !organization_exists(&self.pool, id.0).await? {
                    return Err(StorageError::OrganizationNotFound);
                }
            }
            ConnectionOwner::Project(id) => {
                if !project_exists(&self.pool, id.0).await? {
                    return Err(StorageError::ProjectNotFound);
                }
            }
        }
        let (user_id, organization_id, project_id) = match request.owner {
            ConnectionOwner::User(id) => (Some(id.0), None, None),
            ConnectionOwner::Organization(id) => (None, Some(id.0), None),
            ConnectionOwner::Project(id) => (None, None, Some(id.0)),
        };
        let mut transaction = self.pool.begin().await?;
        let secret_id = match request.credential {
            Some(credential) => {
                let encrypted = self.secret_cipher.encrypt(credential.as_bytes())?;
                let secret_id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO encrypted_secrets
                        (id, ciphertext, nonce, wrapped_key, wrapping_nonce, algorithm, key_version)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(secret_id)
                .bind(encrypted.ciphertext)
                .bind(encrypted.nonce.to_vec())
                .bind(encrypted.wrapped_key)
                .bind(encrypted.wrapping_nonce.to_vec())
                .bind("aes-256-gcm")
                .bind(self.secret_cipher.key_version())
                .execute(&mut *transaction)
                .await?;
                Some(secret_id)
            }
            None => None,
        };
        let row = sqlx::query_as::<_, ConnectionRow>(
            "INSERT INTO connections
                (id, user_id, organization_id, project_id, provider, auth_method, name, status, secret_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'active', $8)
             RETURNING id, user_id, organization_id, project_id, provider, auth_method, name, status, created_at",
        )
        .bind(Uuid::new_v4())
        .bind(user_id)
        .bind(organization_id)
        .bind(project_id)
        .bind(connection_provider_name(request.provider))
        .bind(connection_auth_method_name(request.auth_method))
        .bind(request.name)
        .bind(secret_id)
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;

        row.try_into()
    }

    /// Persists a new project and returns its server-assigned identity.
    pub async fn create_project(
        &self,
        request: CreateProjectRequest,
    ) -> Result<ProjectResponse, StorageError> {
        match &request.owner {
            ProjectOwner::Organization(id) => {
                if !organization_exists(&self.pool, id.0).await? {
                    return Err(StorageError::OrganizationNotFound);
                }
            }
            ProjectOwner::User(id) => {
                if !user_exists(&self.pool, id.0).await? {
                    return Err(StorageError::UserNotFound);
                }
            }
        }
        let (organization_id, user_id) = match request.owner {
            ProjectOwner::Organization(id) => (Some(id.0), None),
            ProjectOwner::User(id) => (None, Some(id.0)),
        };
        let row = sqlx::query_as::<_, ProjectRow>(
            "INSERT INTO projects (id, name, organization_id, user_id)
             VALUES ($1, $2, $3, $4)
             RETURNING id, name, organization_id, user_id, created_at",
        )
        .bind(Uuid::new_v4())
        .bind(request.name)
        .bind(organization_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;

        row.try_into()
    }

    /// Registers a repository under an existing project.
    pub async fn create_repository(
        &self,
        request: CreateRepositoryRequest,
    ) -> Result<RepositoryResponse, StorageError> {
        if !project_exists(&self.pool, request.project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        if let Some(connection_id) = request.connection_id
            && !connection_usable_by_project(&self.pool, connection_id.0, request.project_id.0)
                .await?
        {
            return Err(StorageError::ConnectionNotUsable);
        }
        let row = sqlx::query_as::<_, RepositoryRow>(
            "INSERT INTO repositories
                (id, project_id, name, git_remote_url, default_ref, connection_id)
             VALUES ($1, $2, $3, $4, $5, $6)
             RETURNING id, project_id, name, git_remote_url, default_ref, connection_id, created_at",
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
        .bind(request.connection_id.map(|id| id.0))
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

fn connection_provider_name(provider: ConnectionProvider) -> &'static str {
    match provider {
        ConnectionProvider::Github => "github",
        ConnectionProvider::Gitlab => "gitlab",
        ConnectionProvider::GenericGit => "generic_git",
    }
}

fn connection_auth_method_name(auth_method: ConnectionAuthMethod) -> &'static str {
    match auth_method {
        ConnectionAuthMethod::OAuth => "oauth",
        ConnectionAuthMethod::PersonalAccessToken => "personal_access_token",
        ConnectionAuthMethod::Public => "public",
        ConnectionAuthMethod::HttpsToken => "https_token",
        ConnectionAuthMethod::SshKey => "ssh_key",
    }
}

#[derive(Debug, Error)]
pub enum StorageError {
    /// PostgreSQL rejected or failed to execute an operation.
    #[error("database operation failed")]
    Database(#[from] sqlx::Error),
    /// The requested task is absent.
    #[error("task does not exist")]
    TaskNotFound,
    /// The requested user is absent.
    #[error("user does not exist")]
    UserNotFound,
    /// The requested organization is absent.
    #[error("organization does not exist")]
    OrganizationNotFound,
    /// The requested project is absent.
    #[error("project does not exist")]
    ProjectNotFound,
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
    /// A persisted project has no owner or more than one owner.
    #[error("stored project has an invalid owner")]
    InvalidProjectOwner,
    /// Deployment did not supply a valid base64-encoded 32-byte secret root key.
    #[error("secret root key must be a base64-encoded 32-byte value")]
    InvalidSecretKey,
    /// Credential encryption or decryption failed.
    #[error("credential encryption failed")]
    SecretEncryption,
    /// A persisted connection contains unsupported values.
    #[error("stored connection is invalid")]
    InvalidConnection,
    /// The connection is not owned by the repository's project or its direct owner.
    #[error("connection cannot be used by the repository project")]
    ConnectionNotUsable,
}

#[derive(FromRow)]
struct ProjectRow {
    id: Uuid,
    name: String,
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    created_at: DateTime<Utc>,
}

impl TryFrom<ProjectRow> for ProjectResponse {
    type Error = StorageError;

    fn try_from(row: ProjectRow) -> Result<Self, Self::Error> {
        let owner = match (row.organization_id, row.user_id) {
            (Some(id), None) => ProjectOwner::Organization(OrganizationId(id)),
            (None, Some(id)) => ProjectOwner::User(UserId(id)),
            _ => return Err(StorageError::InvalidProjectOwner),
        };
        Ok(Self {
            id: ProjectId(row.id),
            mrn: magentos_contracts::Mrn::new("project", row.id),
            name: row.name,
            owner,
            created_at: row.created_at,
        })
    }
}

#[derive(FromRow)]
struct OrganizationRow {
    id: Uuid,
    name: String,
    created_at: DateTime<Utc>,
}

impl From<OrganizationRow> for OrganizationResponse {
    fn from(row: OrganizationRow) -> Self {
        Self {
            id: OrganizationId(row.id),
            mrn: magentos_contracts::Mrn::new("organization", row.id),
            name: row.name,
            created_at: row.created_at,
        }
    }
}

#[derive(FromRow)]
struct UserRow {
    id: Uuid,
    name: String,
    created_at: DateTime<Utc>,
}

impl From<UserRow> for UserResponse {
    fn from(row: UserRow) -> Self {
        Self {
            id: UserId(row.id),
            mrn: magentos_contracts::Mrn::new("user", row.id),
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
    connection_id: Option<Uuid>,
    created_at: DateTime<Utc>,
}

impl TryFrom<RepositoryRow> for RepositoryResponse {
    type Error = StorageError;

    fn try_from(row: RepositoryRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: RepositoryId(row.id),
            mrn: magentos_contracts::Mrn::new("repository", row.id),
            project_id: ProjectId(row.project_id),
            name: row.name,
            git_remote_url: row.git_remote_url.parse()?,
            default_ref: row.default_ref,
            connection_id: row.connection_id.map(ConnectionId),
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
struct ConnectionRow {
    id: Uuid,
    user_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    provider: String,
    auth_method: String,
    name: String,
    status: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<ConnectionRow> for ConnectionResponse {
    type Error = StorageError;

    fn try_from(row: ConnectionRow) -> Result<Self, Self::Error> {
        let owner = match (row.user_id, row.organization_id, row.project_id) {
            (Some(id), None, None) => ConnectionOwner::User(UserId(id)),
            (None, Some(id), None) => ConnectionOwner::Organization(OrganizationId(id)),
            (None, None, Some(id)) => ConnectionOwner::Project(ProjectId(id)),
            _ => return Err(StorageError::InvalidConnection),
        };
        let provider = match row.provider.as_str() {
            "github" => ConnectionProvider::Github,
            "gitlab" => ConnectionProvider::Gitlab,
            "generic_git" => ConnectionProvider::GenericGit,
            _ => return Err(StorageError::InvalidConnection),
        };
        let auth_method = match row.auth_method.as_str() {
            "oauth" => ConnectionAuthMethod::OAuth,
            "personal_access_token" => ConnectionAuthMethod::PersonalAccessToken,
            "public" => ConnectionAuthMethod::Public,
            "https_token" => ConnectionAuthMethod::HttpsToken,
            "ssh_key" => ConnectionAuthMethod::SshKey,
            _ => return Err(StorageError::InvalidConnection),
        };
        Ok(Self {
            id: ConnectionId(row.id),
            mrn: magentos_contracts::Mrn::new("connection", row.id),
            owner,
            provider,
            auth_method,
            name: row.name,
            status: row.status,
            created_at: row.created_at,
        })
    }
}

#[derive(FromRow)]
struct IdempotencyRow {
    request_hash: String,
    response_body: sqlx::types::Json<ClaimTaskResponse>,
}

#[cfg(test)]
mod tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    use super::SecretCipher;

    #[test]
    fn encrypts_credentials_with_distinct_ciphertext_and_round_trips() {
        let cipher = SecretCipher::from_base64(&STANDARD.encode([7_u8; 32]), "v1".to_owned())
            .expect("test key must be valid");
        let first = cipher.encrypt(b"token").expect("encryption must succeed");
        let second = cipher.encrypt(b"token").expect("encryption must succeed");

        assert_ne!(first.ciphertext, second.ciphertext);
        assert_eq!(
            cipher.decrypt(&first).expect("decryption must succeed"),
            b"token"
        );
        assert_eq!(
            cipher.decrypt(&second).expect("decryption must succeed"),
            b"token"
        );
    }

    #[test]
    fn rejects_root_keys_with_an_invalid_length() {
        assert!(SecretCipher::from_base64(&STANDARD.encode([7_u8; 31]), "v1".to_owned()).is_err());
    }
}
