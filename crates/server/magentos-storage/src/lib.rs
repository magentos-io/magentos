//! PostgreSQL-backed implementations of Magentos coordination operations.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, OsRng, rand_core::RngCore},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
mod access;
mod agents;
mod attempts;
mod authorization;
mod catalog;
mod change_log;
mod changes;
mod command;
mod controls;
mod dependencies;
mod discussions;
mod duties;
mod environment_changes;
mod environments;
mod features;
mod flows;
mod groups;
mod guardrails;
mod history;
mod instructions;
mod integration;
mod interventions;
mod inventory;
mod kit_images;
mod kits;
mod leases;
mod loops;
mod messages;
mod next;
mod outbox;
mod placement;
mod roles;
mod runner_hosts;
mod scope;
mod secrets;
mod signals;
mod skills;
mod splits;
mod sync_links;
mod tags;
mod tasks;
mod tracker_issues;
mod verification;
mod versioned;
pub use access::AccessSnapshot;
pub use attempts::{ATTEMPTS_CHANNEL, AttemptListener};
pub use change_log::{ChangeContext, CommitBatch, CommitListener, with_change_context};
pub use changes::{ChangeFilter, ChangeProposalTarget, PushTarget};
use chrono::{DateTime, Duration, Utc};
use command::{Audited, Executed, NewEvent, append_event, request_hash};
pub use environments::TaskEnvironment;
pub use integration::{Ending, IntegrationTarget, ObservedCheck, Standing, StoredCheck};
pub use interventions::INTERVENTIONS;
use magentos_contracts::{
    ACCOUNT_DISABLED_EVENT, ACCOUNT_PROVISIONED_EVENT, ACCOUNT_UPDATED_EVENT, AccountResponse,
    AgentId, AgentPrincipal, ClaimTaskRequest, ClaimTaskResponse, ConnectionAuthMethod,
    ConnectionId, ConnectionOwner, ConnectionProvider, ConnectionResponse, CreateConnectionRequest,
    CreateOrganizationRequest, CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest,
    CreateTenantRequest, DeleteResourceResponse, EventEnvelope, LeaseResponse, OAuthClient,
    OrganizationId, OrganizationResponse, ProjectId, ProjectOwner, ProjectResponse,
    ReleaseTaskRequest, ReleasedBy, RenewTaskRequest, RepositoryId, RepositoryResponse,
    ResourceKind, ResourceTreeNode, ResourceTreeResponse, SetRepositoryConnectionRequest,
    StartDeviceAuthorizationRequest, StartOAuthConnectionRequest, StartOAuthConnectionResponse,
    TASK_CLAIMED, TASK_LEASE_EXPIRED, TASK_LEASE_RENEWED, TASK_RELEASED, TagSelector, TaskClaimed,
    TaskCursor, TaskDetailResponse, TaskExternalLinkResponse, TaskId, TaskKind, TaskLeaseExpired,
    TaskLeaseRenewed, TaskListItem, TaskReleased, TaskRepositoryResponse, TaskResponse, TenantId,
    TenantResponse, UpdateProjectRequest, UserId, UserResponse, renew_before, validate_create_task,
    validate_create_tenant, validate_update_project,
};
use magentos_domain::TaskStatus;
pub use outbox::{DeliveryId, OutboxDelivery, OutboxDestination, OutboxEvent};
pub use placement::{AgentFacts, BusyFacts, NewReservation, PLANNED_TASKS, PlacementFacts};
pub use secrets::{SecretKey, TaskSecretRef};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Row, Transaction, types::Json};
use thiserror::Error;
use url::Url;
use uuid::Uuid;

/// The control plane's schema, embedded at compile time. The API and the
/// worker apply it at startup, and tests apply it through
/// `#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]`, so that no crate
/// spells out where `migrations/` lies relative to it.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../../migrations");

pub(crate) const TASK_LEASE_RESOURCE_TYPE: &str = "task";
const ORGANIZATION_CREATE_SCOPE: &str = "organizations.create";
const TENANT_CREATE_SCOPE: &str = "tenants.create";
const ACCOUNT_APPLY_OPERATION: &str = "events.apply_account";
const CONNECTION_CREATE_SCOPE: &str = "connections.create";
const OAUTH_START_SCOPE: &str = "connections.oauth.start";
const OAUTH_CONSUME_SCOPE: &str = "connections.oauth.consume";
const OAUTH_DEVICE_START_SCOPE: &str = "connections.oauth.device.start";
const OAUTH_DEVICE_POLL_SCOPE: &str = "connections.oauth.device.poll";
const OAUTH_DEVICE_COMPLETE_SCOPE: &str = "connections.oauth.device.complete";
const PROJECT_CREATE_SCOPE: &str = "projects.create";
const PROJECT_UPDATE_SCOPE: &str = "projects.update";
const REPOSITORY_CREATE_SCOPE: &str = "repositories.create";
const REPOSITORY_SET_CONNECTION_SCOPE: &str = "repositories.set_connection";
const TASK_CREATE_SCOPE: &str = "tasks.create";
const TASK_CLAIM_SCOPE: &str = "tasks.claim";
const TASK_RENEW_SCOPE: &str = "tasks.renew";
const TASK_RELEASE_SCOPE: &str = "tasks.release";
const ORGANIZATION_DELETE_SCOPE: &str = "organizations.delete";
const USER_DELETE_SCOPE: &str = "users.delete";
const PROJECT_DELETE_SCOPE: &str = "projects.delete";
const REPOSITORY_DELETE_SCOPE: &str = "repositories.delete";
const CONNECTION_DELETE_SCOPE: &str = "connections.delete";
const TASK_DELETE_SCOPE: &str = "tasks.delete";
const DEFAULT_TASK_LIST_LIMIT: u32 = 50;
const MAX_TASK_LIST_LIMIT: u32 = 200;
const DEFAULT_LIST_LIMIT: u32 = 50;
const MAX_LIST_LIMIT: u32 = 200;
const OAUTH_AUTHORIZATION_TTL_MINUTES: i64 = 10;

/// OAuth client configuration resolved from the database or deployment environment.
#[derive(Clone)]
pub struct OAuthProviderConfiguration {
    /// OAuth client identifier.
    pub client_id: String,
    /// OAuth client secret retained only on the API server.
    pub client_secret: String,
    /// Provider authorization endpoint.
    pub authorization_url: Url,
    /// Provider token endpoint.
    pub token_url: Url,
    /// Requested OAuth scopes.
    pub scopes: Vec<String>,
    /// Registered callback URL of the client that starts the flow.
    pub redirect_uri: Url,
}

/// A state-validated OAuth callback ready for server-side token exchange.
pub struct PendingOAuthAuthorization {
    /// Connection metadata that receives the exchanged access token.
    pub connection: CreateConnectionRequest,
    /// PKCE verifier associated with the authorization request.
    pub code_verifier: String,
    /// Client that started the flow, whose redirect URI the exchange must repeat.
    pub client: OAuthClient,
}

/// A device authorization the API may ask the provider about.
pub struct PendingDeviceAuthorization {
    /// Connection metadata that receives the access token.
    pub connection: CreateConnectionRequest,
    /// The provider's device code, which never leaves the API.
    pub device_code: String,
    /// Seconds the provider asks between polls.
    pub interval: u32,
}

/// Whether a poll may go to the provider now.
pub enum DevicePoll {
    /// The previous poll was too recent; ask again after `interval` seconds.
    TooSoon {
        /// Seconds to wait.
        interval: u32,
    },
    /// Ask the provider.
    Ready(PendingDeviceAuthorization),
}

/// A connection's decrypted credential for server-side provider calls.
///
/// This value exists only inside the API and worker processes. Its `Debug`
/// output is redacted, and it must never be serialized, logged, returned from
/// an endpoint, or handed to a runner.
#[derive(Clone)]
pub struct ConnectionCredential {
    /// Connection the credential belongs to.
    pub connection_id: ConnectionId,
    /// Provider kind that selects the adapter.
    pub provider: ConnectionProvider,
    /// Credential method used by the connection.
    pub auth_method: ConnectionAuthMethod,
    /// Non-secret provider settings, such as `base_url` or `email`.
    pub provider_config: serde_json::Value,
    secret: Option<String>,
}

impl ConnectionCredential {
    /// Returns the decrypted secret, absent for public connections.
    pub fn secret(&self) -> Option<&str> {
        self.secret.as_deref()
    }
}

impl std::fmt::Debug for ConnectionCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConnectionCredential")
            .field("connection_id", &self.connection_id)
            .field("provider", &self.provider)
            .field("auth_method", &self.auth_method)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

/// Encrypts credentials with a per-secret data key wrapped by the configured root key.
#[derive(Clone)]
pub struct SecretCipher {
    root_key: [u8; 32],
    key_version: String,
}

/// Whether `agent` is an enabled agent of `project_id`, so a task of the
/// project may be assigned to it.
async fn agent_assignable(
    pool: &PgPool,
    agent: AgentId,
    project_id: Uuid,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM agents
                       WHERE id = $1 AND project_id = $2 AND disabled_at IS NULL)",
    )
    .bind(agent.0)
    .bind(project_id)
    .fetch_one(pool)
    .await?)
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

async fn repository_project_id(
    pool: &PgPool,
    repository_id: Uuid,
) -> Result<Option<Uuid>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT project_id FROM repositories WHERE id = $1")
            .bind(repository_id)
            .fetch_optional(pool)
            .await?,
    )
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

async fn ensure_connection_owner_exists(
    pool: &PgPool,
    owner: &ConnectionOwner,
) -> Result<(), StorageError> {
    let exists = match owner {
        ConnectionOwner::User(id) => user_exists(pool, id.0).await?,
        ConnectionOwner::Organization(id) => organization_exists(pool, id.0).await?,
        ConnectionOwner::Project(id) => project_exists(pool, id.0).await?,
    };
    if exists {
        return Ok(());
    }
    Err(match owner {
        ConnectionOwner::User(_) => StorageError::UserNotFound,
        ConnectionOwner::Organization(_) => StorageError::OrganizationNotFound,
        ConnectionOwner::Project(_) => StorageError::ProjectNotFound,
    })
}

fn connection_owner_ids(owner: &ConnectionOwner) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>) {
    match owner {
        ConnectionOwner::User(id) => (Some(id.0), None, None),
        ConnectionOwner::Organization(id) => (None, Some(id.0), None),
        ConnectionOwner::Project(id) => (None, None, Some(id.0)),
    }
}

fn connection_owner_from_ids(
    user_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
) -> Result<ConnectionOwner, StorageError> {
    match (user_id, organization_id, project_id) {
        (Some(id), None, None) => Ok(ConnectionOwner::User(UserId(id))),
        (None, Some(id), None) => Ok(ConnectionOwner::Organization(OrganizationId(id))),
        (None, None, Some(id)) => Ok(ConnectionOwner::Project(ProjectId(id))),
        _ => Err(StorageError::OAuthAuthorizationInvalid),
    }
}

fn random_url_safe_value() -> String {
    let mut value = [0_u8; 32];
    rand::thread_rng().fill_bytes(&mut value);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value)
}

fn hash_value(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn hash_url_safe(value: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(value.as_bytes()))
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

async fn insert_encrypted_secret(
    transaction: &mut Transaction<'_, Postgres>,
    secret_id: Uuid,
    encrypted: EncryptedSecret,
    key_version: &str,
) -> Result<(), StorageError> {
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
    .bind(key_version)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn load_encrypted_secret(
    transaction: &mut Transaction<'_, Postgres>,
    secret_id: Uuid,
) -> Result<EncryptedSecret, StorageError> {
    let row = sqlx::query_as::<_, EncryptedSecretRow>(
        "SELECT ciphertext, nonce, wrapped_key, wrapping_nonce
         FROM encrypted_secrets WHERE id = $1",
    )
    .bind(secret_id)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(StorageError::OAuthConfigurationInvalid)?;
    EncryptedSecret::try_from(row)
}

impl TryFrom<EncryptedSecretRow> for EncryptedSecret {
    type Error = StorageError;

    fn try_from(row: EncryptedSecretRow) -> Result<Self, Self::Error> {
        let nonce: [u8; 12] = row
            .nonce
            .try_into()
            .map_err(|_| StorageError::SecretEncryption)?;
        let wrapping_nonce: [u8; 12] = row
            .wrapping_nonce
            .try_into()
            .map_err(|_| StorageError::SecretEncryption)?;
        Ok(Self {
            ciphertext: row.ciphertext,
            nonce,
            wrapped_key: row.wrapped_key,
            wrapping_nonce,
        })
    }
}

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
    secret_cipher: Option<SecretCipher>,
}

impl Store {
    /// Creates a store without a credential cipher.
    ///
    /// This supports coordination operations that do not access credentials.
    /// Use [`Self::with_secret_cipher`] before creating connections.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            secret_cipher: None,
        }
    }

    /// Creates a store that may encrypt connection credentials.
    pub fn with_secret_cipher(pool: PgPool, secret_cipher: SecretCipher) -> Self {
        Self {
            pool,
            secret_cipher: Some(secret_cipher),
        }
    }

    /// Whether the store's pool was closed, after which every query fails.
    pub fn is_closed(&self) -> bool {
        self.pool.is_closed()
    }

    /// Performs a lightweight PostgreSQL query for readiness probes.
    pub async fn check_ready(&self) -> Result<(), StorageError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Persists an organization that can own projects and connections.
    ///
    /// Repeating the same key and input returns the original organization.
    pub async fn create_organization(
        &self,
        request: CreateOrganizationRequest,
        idempotency_key: &str,
    ) -> Result<OrganizationResponse, StorageError> {
        let hash = request_hash(ORGANIZATION_CREATE_SCOPE, &request)?;
        self.run_command(
            ORGANIZATION_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, OrganizationRow>(
                    "INSERT INTO organizations (id, name) VALUES ($1, $2)
                     RETURNING id, name, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(request.name)
                .fetch_one(&mut **transaction)
                .await?;
                Ok(Executed {
                    response: row.into(),
                    events: Vec::new(),
                })
            },
        )
        .await
    }

    /// Creates a tenant.
    pub async fn create_tenant(
        &self,
        request: CreateTenantRequest,
        idempotency_key: &str,
    ) -> Result<TenantResponse, StorageError> {
        validate_create_tenant(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(TENANT_CREATE_SCOPE, &request)?;
        self.run_command(
            TENANT_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, TenantRow>(
                    "INSERT INTO tenants (id, slug, name) VALUES ($1, $2, $3)
                     RETURNING id, slug, name, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(&request.slug)
                .bind(&request.name)
                .fetch_one(&mut **transaction)
                .await?;
                Ok(Executed {
                    response: row.into(),
                    events: Vec::new(),
                })
            },
        )
        .await
    }

    /// Returns a tenant by its stable identifier.
    pub async fn get_tenant(&self, tenant_id: TenantId) -> Result<TenantResponse, StorageError> {
        let row = sqlx::query_as::<_, TenantRow>(
            "SELECT id, slug, name, created_at FROM tenants WHERE id = $1",
        )
        .bind(tenant_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::TenantNotFound)?;
        Ok(row.into())
    }

    /// Lists tenants oldest first.
    pub async fn list_tenants(&self) -> Result<Vec<TenantResponse>, StorageError> {
        let rows = sqlx::query_as::<_, TenantRow>(
            "SELECT id, slug, name, created_at FROM tenants ORDER BY created_at, id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(TenantResponse::from).collect())
    }

    /// Returns an organization by its stable identifier.
    pub async fn get_organization(
        &self,
        organization_id: OrganizationId,
    ) -> Result<OrganizationResponse, StorageError> {
        let row = sqlx::query_as::<_, OrganizationRow>(
            "SELECT id, name, created_at FROM organizations WHERE id = $1",
        )
        .bind(organization_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::OrganizationNotFound)?;
        Ok(row.into())
    }

    /// Lists organizations oldest first.
    pub async fn list_organizations(
        &self,
        limit: Option<u32>,
    ) -> Result<Vec<OrganizationResponse>, StorageError> {
        let rows = sqlx::query_as::<_, OrganizationRow>(
            "SELECT id, name, created_at FROM organizations ORDER BY created_at, id LIMIT $1",
        )
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(OrganizationResponse::from).collect())
    }

    /// Applies one event of the identity service's accounts, once: the
    /// user it describes is created or brought up to date. Returns whether it
    /// changed anything: `false` for a redelivery or an event of no interest.
    pub async fn apply_account_event(&self, event: &EventEnvelope) -> Result<bool, StorageError> {
        if !matches!(
            event.event_type.as_str(),
            ACCOUNT_PROVISIONED_EVENT | ACCOUNT_UPDATED_EVENT | ACCOUNT_DISABLED_EVENT
        ) {
            return Ok(false);
        }
        let account: AccountResponse = serde_json::from_value(event.data.clone())
            .map_err(|error| StorageError::InvalidEvent(error.to_string()))?;
        let mut transaction = self.begin_change(ACCOUNT_APPLY_OPERATION).await?;
        let first = sqlx::query(
            "INSERT INTO consumed_events (source, event_id, event_type) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(&event.source)
        .bind(&event.id)
        .bind(&event.event_type)
        .execute(&mut *transaction)
        .await?
        .rows_affected()
            == 1;
        if first {
            upsert_user(&mut transaction, &account).await?;
        }
        transaction.commit().await?;
        Ok(first)
    }

    /// Records a user as its account describes it, outside the event flow:
    /// for tests and tools that stand in for the identity service.
    pub async fn provision_user(
        &self,
        account: &AccountResponse,
    ) -> Result<UserResponse, StorageError> {
        let mut transaction = self.begin_change(ACCOUNT_APPLY_OPERATION).await?;
        upsert_user(&mut transaction, account).await?;
        transaction.commit().await?;
        self.get_user(account.id).await
    }

    /// Returns a user by its stable identifier.
    pub async fn get_user(&self, user_id: UserId) -> Result<UserResponse, StorageError> {
        let row = sqlx::query_as::<_, UserRow>(&format!(
            "SELECT {USER_COLUMNS} FROM users WHERE id = $1"
        ))
        .bind(user_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::UserNotFound)?;
        Ok(row.into())
    }

    /// Lists users oldest first.
    pub async fn list_users(&self, limit: Option<u32>) -> Result<Vec<UserResponse>, StorageError> {
        let rows = sqlx::query_as::<_, UserRow>(&format!(
            "SELECT {USER_COLUMNS} FROM users ORDER BY created_at, id LIMIT $1"
        ))
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(UserResponse::from).collect())
    }

    /// Persists a provider or generic Git connection and encrypts any supplied credential.
    ///
    /// Repeating the same key and input returns the original connection. The
    /// credential is not part of that comparison, so that no digest of it is
    /// stored: a retry must reuse a key only for the same connection.
    pub async fn create_connection(
        &self,
        request: CreateConnectionRequest,
        idempotency_key: &str,
    ) -> Result<ConnectionResponse, StorageError> {
        self.ensure_connection_owner(&request).await?;
        let mut fingerprint = serde_json::to_value(&request)?;
        if let Some(fields) = fingerprint.as_object_mut() {
            fields.remove("credential");
        }
        let hash = request_hash(CONNECTION_CREATE_SCOPE, &fingerprint)?;
        self.run_command(
            CONNECTION_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                Ok(Executed {
                    response: self.insert_connection(transaction, request).await?,
                    events: Vec::new(),
                })
            },
        )
        .await
    }

    /// Persists the connection an OAuth authorization produced.
    ///
    /// No idempotency key: the authorization it completes can be consumed once.
    pub async fn create_oauth_connection(
        &self,
        request: CreateConnectionRequest,
    ) -> Result<ConnectionResponse, StorageError> {
        self.ensure_connection_owner(&request).await?;
        let mut transaction = self.begin_change(CONNECTION_CREATE_SCOPE).await?;
        let response = self.insert_connection(&mut transaction, request).await?;
        transaction.commit().await?;
        Ok(response)
    }

    async fn ensure_connection_owner(
        &self,
        request: &CreateConnectionRequest,
    ) -> Result<(), StorageError> {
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
        Ok(())
    }

    async fn insert_connection(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        request: CreateConnectionRequest,
    ) -> Result<ConnectionResponse, StorageError> {
        let secret_cipher = self
            .secret_cipher
            .as_ref()
            .ok_or(StorageError::SecretCipherNotConfigured)?;
        let (user_id, organization_id, project_id) = match request.owner {
            ConnectionOwner::User(id) => (Some(id.0), None, None),
            ConnectionOwner::Organization(id) => (None, Some(id.0), None),
            ConnectionOwner::Project(id) => (None, None, Some(id.0)),
        };
        let secret_id = match request.credential {
            Some(credential) => {
                let encrypted = secret_cipher.encrypt(credential.as_bytes())?;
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
                .bind(secret_cipher.key_version())
                .execute(&mut **transaction)
                .await?;
                Some(secret_id)
            }
            None => None,
        };
        let row = sqlx::query_as::<_, ConnectionRow>(
            "INSERT INTO connections
                (id, user_id, organization_id, project_id, provider, auth_method, name, provider_config, status, secret_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'active', $9)
             RETURNING id, user_id, organization_id, project_id, provider, auth_method, name, provider_config, status, created_at",
        )
        .bind(Uuid::new_v4())
        .bind(user_id)
        .bind(organization_id)
        .bind(project_id)
        .bind(connection_provider_name(&request.provider))
        .bind(connection_auth_method_name(request.auth_method))
        .bind(request.name)
        .bind(Json(request.provider_config))
        .bind(secret_id)
        .fetch_one(&mut **transaction)
        .await?;
        row.try_into()
    }

    /// Returns a connection by its stable identifier without credential material.
    pub async fn get_connection(
        &self,
        connection_id: ConnectionId,
    ) -> Result<ConnectionResponse, StorageError> {
        let row = sqlx::query_as::<_, ConnectionRow>(
            "SELECT id, user_id, organization_id, project_id, provider, auth_method, name,
                    provider_config, status, created_at
             FROM connections WHERE id = $1",
        )
        .bind(connection_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::ConnectionNotFound)?;
        row.try_into()
    }

    /// Loads and decrypts a connection's credential for a server-side provider call.
    ///
    /// This performs no ownership check: the caller must already have authorized
    /// the operation. Prefer [`Self::connection_credential_for_project`] whenever
    /// the operation acts on behalf of a project. Revoked connections and
    /// connections awaiting reconnection are rejected with
    /// [`StorageError::ConnectionNotActive`].
    pub async fn connection_credential(
        &self,
        connection_id: ConnectionId,
    ) -> Result<ConnectionCredential, StorageError> {
        let row = sqlx::query_as::<_, ConnectionCredentialRow>(
            "SELECT c.provider, c.auth_method, c.provider_config, c.status,
                    s.ciphertext, s.nonce, s.wrapped_key, s.wrapping_nonce
             FROM connections c
             LEFT JOIN encrypted_secrets s ON s.id = c.secret_id
             WHERE c.id = $1",
        )
        .bind(connection_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::ConnectionNotFound)?;
        if row.status != "active" {
            return Err(StorageError::ConnectionNotActive);
        }

        let provider =
            ConnectionProvider::new(row.provider).map_err(|_| StorageError::InvalidConnection)?;
        let auth_method = parse_connection_auth_method(&row.auth_method)?;
        let secret = match (
            row.ciphertext,
            row.nonce,
            row.wrapped_key,
            row.wrapping_nonce,
        ) {
            (Some(ciphertext), Some(nonce), Some(wrapped_key), Some(wrapping_nonce)) => {
                let cipher = self
                    .secret_cipher
                    .as_ref()
                    .ok_or(StorageError::SecretCipherNotConfigured)?;
                let encrypted = EncryptedSecret::try_from(EncryptedSecretRow {
                    ciphertext,
                    nonce,
                    wrapped_key,
                    wrapping_nonce,
                })?;
                let plaintext = cipher.decrypt(&encrypted)?;
                Some(
                    String::from_utf8(plaintext)
                        .map_err(|_| StorageError::InvalidSecretEncoding)?,
                )
            }
            _ => None,
        };

        Ok(ConnectionCredential {
            connection_id,
            provider,
            auth_method,
            provider_config: row.provider_config.0,
            secret,
        })
    }

    /// Like [`Self::connection_credential`], but only when the project may use the connection.
    ///
    /// A connection is usable by a project when the project, or the project's
    /// direct user or organization owner, owns it.
    pub async fn connection_credential_for_project(
        &self,
        connection_id: ConnectionId,
        project_id: ProjectId,
    ) -> Result<ConnectionCredential, StorageError> {
        if !connection_usable_by_project(&self.pool, connection_id.0, project_id.0).await? {
            return Err(StorageError::ConnectionNotUsable);
        }
        self.connection_credential(connection_id).await
    }

    /// Lists connections oldest first, optionally filtered by owner, provider, or status.
    pub async fn list_connections(
        &self,
        user_id: Option<UserId>,
        organization_id: Option<OrganizationId>,
        project_id: Option<ProjectId>,
        provider: Option<String>,
        status: Option<String>,
        limit: Option<u32>,
    ) -> Result<Vec<ConnectionResponse>, StorageError> {
        let rows = sqlx::query_as::<_, ConnectionRow>(
            "SELECT id, user_id, organization_id, project_id, provider, auth_method, name,
                    provider_config, status, created_at
             FROM connections
             WHERE ($1::uuid IS NULL OR user_id = $1)
               AND ($2::uuid IS NULL OR organization_id = $2)
               AND ($3::uuid IS NULL OR project_id = $3)
               AND ($4::text IS NULL OR provider = $4)
               AND ($5::text IS NULL OR status = $5)
             ORDER BY created_at, id
             LIMIT $6",
        )
        .bind(user_id.map(|id| id.0))
        .bind(organization_id.map(|id| id.0))
        .bind(project_id.map(|id| id.0))
        .bind(provider)
        .bind(status)
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(ConnectionResponse::try_from).collect()
    }

    /// Begins a single-use PKCE OAuth authorization and returns the provider URL.
    pub async fn start_oauth_authorization(
        &self,
        request: StartOAuthConnectionRequest,
        configuration: &OAuthProviderConfiguration,
    ) -> Result<StartOAuthConnectionResponse, StorageError> {
        let secret_cipher = self
            .secret_cipher
            .as_ref()
            .ok_or(StorageError::SecretCipherNotConfigured)?;
        ensure_connection_owner_exists(&self.pool, &request.owner).await?;

        let state = random_url_safe_value();
        let code_verifier = random_url_safe_value();
        let state_hash = hash_value(&state);
        let code_challenge = hash_url_safe(&code_verifier);
        let (user_id, organization_id, project_id) = connection_owner_ids(&request.owner);
        let encrypted = secret_cipher.encrypt(code_verifier.as_bytes())?;
        let verifier_secret_id = Uuid::new_v4();
        let mut transaction = self.begin_change(OAUTH_START_SCOPE).await?;
        insert_encrypted_secret(
            &mut transaction,
            verifier_secret_id,
            encrypted,
            secret_cipher.key_version(),
        )
        .await?;
        sqlx::query(
            "INSERT INTO oauth_authorizations
                (state_hash, user_id, organization_id, project_id, provider, name, provider_config,
                 code_verifier_secret_id, client, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now() + make_interval(mins => $10))",
        )
        .bind(state_hash)
        .bind(user_id)
        .bind(organization_id)
        .bind(project_id)
        .bind(request.provider.as_str())
        .bind(request.name)
        .bind(Json(request.provider_config))
        .bind(verifier_secret_id)
        .bind(request.client.as_str())
        .bind(OAUTH_AUTHORIZATION_TTL_MINUTES as i32)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let mut authorization_url = configuration.authorization_url.clone();
        authorization_url
            .query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &configuration.client_id)
            .append_pair("redirect_uri", configuration.redirect_uri.as_str())
            .append_pair("scope", &configuration.scopes.join(" "))
            .append_pair("state", &state)
            .append_pair("code_challenge", &code_challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(StartOAuthConnectionResponse { authorization_url })
    }

    /// Consumes a single-use OAuth state before an external token exchange.
    pub async fn consume_oauth_authorization(
        &self,
        state: &str,
    ) -> Result<PendingOAuthAuthorization, StorageError> {
        let secret_cipher = self
            .secret_cipher
            .as_ref()
            .ok_or(StorageError::SecretCipherNotConfigured)?;
        let state_hash = hash_value(state);
        let mut transaction = self.begin_change(OAUTH_CONSUME_SCOPE).await?;
        let row = sqlx::query_as::<_, OAuthAuthorizationRow>(
            "SELECT user_id, organization_id, project_id, provider, name, provider_config,
                    code_verifier_secret_id, client
             FROM oauth_authorizations
             WHERE state_hash = $1 AND consumed_at IS NULL AND expires_at > now()
             FOR UPDATE",
        )
        .bind(&state_hash)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(StorageError::OAuthAuthorizationInvalid)?;
        sqlx::query("UPDATE oauth_authorizations SET consumed_at = now() WHERE state_hash = $1")
            .bind(state_hash)
            .execute(&mut *transaction)
            .await?;
        let secret = load_encrypted_secret(&mut transaction, row.code_verifier_secret_id).await?;
        transaction.commit().await?;
        let code_verifier = String::from_utf8(secret_cipher.decrypt(&secret)?)
            .map_err(|_| StorageError::InvalidSecretEncoding)?;
        let owner = connection_owner_from_ids(row.user_id, row.organization_id, row.project_id)?;
        let provider =
            ConnectionProvider::new(row.provider).map_err(|_| StorageError::InvalidConnection)?;
        Ok(PendingOAuthAuthorization {
            connection: CreateConnectionRequest {
                owner,
                provider,
                auth_method: ConnectionAuthMethod::OAuth,
                name: row.name,
                provider_config: row.provider_config.0,
                credential: None,
            },
            code_verifier,
            client: OAuthClient::from_stored(&row.client)
                .ok_or(StorageError::OAuthAuthorizationInvalid)?,
        })
    }

    /// Looks up a database-managed OAuth provider configuration.
    ///
    /// `key` is the provider's name, or the provider's name and a client
    /// joined by an underscore for a client other than the command line,
    /// such as `github_web`.
    pub async fn oauth_provider_configuration(
        &self,
        key: &str,
    ) -> Result<Option<OAuthProviderConfiguration>, StorageError> {
        let row = sqlx::query_as::<_, OAuthProviderConfigurationRow>(
            "SELECT client_id, client_secret_id, authorization_url, token_url, scopes, redirect_uri
             FROM oauth_provider_configurations WHERE provider = $1",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let secret_id = row
            .client_secret_id
            .ok_or(StorageError::OAuthConfigurationInvalid)?;
        let secret_cipher = self
            .secret_cipher
            .as_ref()
            .ok_or(StorageError::SecretCipherNotConfigured)?;
        let mut transaction = self.begin_read().await?;
        let secret = load_encrypted_secret(&mut transaction, secret_id).await?;
        transaction.commit().await?;
        let client_secret = String::from_utf8(secret_cipher.decrypt(&secret)?)
            .map_err(|_| StorageError::InvalidSecretEncoding)?;
        Ok(Some(OAuthProviderConfiguration {
            client_id: row.client_id,
            client_secret,
            authorization_url: row
                .authorization_url
                .parse()
                .map_err(StorageError::InvalidOAuthUrl)?,
            token_url: row
                .token_url
                .parse()
                .map_err(StorageError::InvalidOAuthUrl)?,
            scopes: row.scopes.0,
            redirect_uri: row
                .redirect_uri
                .parse()
                .map_err(StorageError::InvalidOAuthUrl)?,
        }))
    }

    /// Records a device authorization the provider just issued.
    ///
    /// The provider's device code is encrypted and never returned: the caller
    /// polls with the id this returns.
    pub async fn start_device_authorization(
        &self,
        request: StartDeviceAuthorizationRequest,
        device_code: &str,
        interval: u32,
        expires_in: u32,
    ) -> Result<Uuid, StorageError> {
        let secret_cipher = self
            .secret_cipher
            .as_ref()
            .ok_or(StorageError::SecretCipherNotConfigured)?;
        ensure_connection_owner_exists(&self.pool, &request.owner).await?;

        let id = Uuid::new_v4();
        let secret_id = Uuid::new_v4();
        let (user_id, organization_id, project_id) = connection_owner_ids(&request.owner);
        let encrypted = secret_cipher.encrypt(device_code.as_bytes())?;
        let mut transaction = self.begin_change(OAUTH_DEVICE_START_SCOPE).await?;
        insert_encrypted_secret(
            &mut transaction,
            secret_id,
            encrypted,
            secret_cipher.key_version(),
        )
        .await?;
        sqlx::query(
            "INSERT INTO oauth_device_authorizations
                (id, user_id, organization_id, project_id, provider, name, provider_config,
                 device_code_secret_id, interval_seconds, next_poll_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     now() + make_interval(secs => $9), now() + make_interval(secs => $10))",
        )
        .bind(id)
        .bind(user_id)
        .bind(organization_id)
        .bind(project_id)
        .bind(request.provider.as_str())
        .bind(request.name)
        .bind(Json(request.provider_config))
        .bind(secret_id)
        .bind(interval as i32)
        .bind(expires_in as f64)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(id)
    }

    /// Decides whether the provider may be asked about a device authorization
    /// now, and reserves the next interval if so.
    ///
    /// The reservation is what stops two pollers, or one eager one, from asking
    /// the provider more often than it allows.
    pub async fn begin_device_poll(&self, id: Uuid) -> Result<DevicePoll, StorageError> {
        let secret_cipher = self
            .secret_cipher
            .as_ref()
            .ok_or(StorageError::SecretCipherNotConfigured)?;
        let mut transaction = self.begin_change(OAUTH_DEVICE_POLL_SCOPE).await?;
        let row = sqlx::query_as::<_, OAuthDeviceAuthorizationRow>(
            "SELECT user_id, organization_id, project_id, provider, name, provider_config,
                    device_code_secret_id, interval_seconds, next_poll_at > now() AS waiting
             FROM oauth_device_authorizations
             WHERE id = $1 AND expires_at > now()
             FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(StorageError::OAuthAuthorizationInvalid)?;
        if row.waiting {
            return Ok(DevicePoll::TooSoon {
                interval: row.interval_seconds as u32,
            });
        }
        sqlx::query(
            "UPDATE oauth_device_authorizations
             SET next_poll_at = now() + make_interval(secs => interval_seconds)
             WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        let secret = load_encrypted_secret(&mut transaction, row.device_code_secret_id).await?;
        transaction.commit().await?;
        let device_code = String::from_utf8(secret_cipher.decrypt(&secret)?)
            .map_err(|_| StorageError::InvalidSecretEncoding)?;
        Ok(DevicePoll::Ready(PendingDeviceAuthorization {
            connection: CreateConnectionRequest {
                owner: connection_owner_from_ids(row.user_id, row.organization_id, row.project_id)?,
                provider: ConnectionProvider::new(row.provider)
                    .map_err(|_| StorageError::InvalidConnection)?,
                auth_method: ConnectionAuthMethod::OAuth,
                name: row.name,
                provider_config: row.provider_config.0,
                credential: None,
            },
            device_code,
            interval: row.interval_seconds as u32,
        }))
    }

    /// Lengthens the polling interval after the provider asked to slow down.
    pub async fn slow_down_device_authorization(
        &self,
        id: Uuid,
        interval: u32,
    ) -> Result<(), StorageError> {
        let mut transaction = self.begin_change(OAUTH_DEVICE_POLL_SCOPE).await?;
        sqlx::query(
            "UPDATE oauth_device_authorizations
             SET interval_seconds = LEAST(GREATEST(interval_seconds, $2), 60),
                 next_poll_at = now() + make_interval(secs => LEAST(GREATEST(interval_seconds, $2), 60))
             WHERE id = $1",
        )
        .bind(id)
        .bind(interval as i32)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Ends a device authorization that was refused or expired at the provider.
    pub async fn abandon_device_authorization(&self, id: Uuid) -> Result<(), StorageError> {
        let mut transaction = self.begin_change(OAUTH_DEVICE_COMPLETE_SCOPE).await?;
        delete_device_authorization(&mut transaction, id).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Claims a device authorization and stores the connection it produced, in
    /// one transaction.
    ///
    /// Claiming deletes the row, so of two polls that both obtained a token
    /// only one creates a connection; the other is told the authorization is
    /// no longer valid.
    pub async fn complete_device_authorization(
        &self,
        id: Uuid,
        request: CreateConnectionRequest,
    ) -> Result<ConnectionResponse, StorageError> {
        self.ensure_connection_owner(&request).await?;
        let mut transaction = self.begin_change(OAUTH_DEVICE_COMPLETE_SCOPE).await?;
        if !delete_device_authorization(&mut transaction, id).await? {
            return Err(StorageError::OAuthAuthorizationInvalid);
        }
        let response = self.insert_connection(&mut transaction, request).await?;
        transaction.commit().await?;
        Ok(response)
    }

    /// Persists a new project and returns its server-assigned identity.
    pub async fn create_project(
        &self,
        request: CreateProjectRequest,
        idempotency_key: &str,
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
        let hash = request_hash(PROJECT_CREATE_SCOPE, &request)?;
        self.run_command(
            PROJECT_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let (organization_id, user_id) = match request.owner {
                    ProjectOwner::Organization(id) => (Some(id.0), None),
                    ProjectOwner::User(id) => (None, Some(id.0)),
                };
                let row = sqlx::query_as::<_, ProjectRow>(
                    "INSERT INTO projects (id, name, organization_id, user_id)
                     VALUES ($1, $2, $3, $4)
                     RETURNING id, name, organization_id, user_id, max_lease_seconds, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(request.name)
                .bind(organization_id)
                .bind(user_id)
                .fetch_one(&mut **transaction)
                .await?;
                let response = ProjectResponse::try_from(row)?;
                let event = NewEvent::new(
                    "project",
                    response.id.0,
                    "io.magentos.project.created.v1",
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

    /// Returns a project by its stable identifier.
    pub async fn get_project(
        &self,
        project_id: ProjectId,
    ) -> Result<ProjectResponse, StorageError> {
        let row = sqlx::query_as::<_, ProjectRow>(
            "SELECT id, name, organization_id, user_id, max_lease_seconds, created_at
             FROM projects WHERE id = $1",
        )
        .bind(project_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::ProjectNotFound)?;
        row.try_into()
    }

    /// Sets how long a lease on the project's tasks may last.
    ///
    /// A lease already granted keeps its expiry; the new cap applies to the next
    /// claim or renewal. Repeating the same key and input returns the original
    /// project.
    pub async fn update_project(
        &self,
        project_id: ProjectId,
        request: UpdateProjectRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<ProjectResponse, StorageError> {
        validate_update_project(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(PROJECT_UPDATE_SCOPE, &(project_id, &request))?;
        self.run_command(
            PROJECT_UPDATE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, ProjectRow>(
                    "UPDATE projects
                     SET name = COALESCE($2, name),
                         max_lease_seconds = COALESCE($3, max_lease_seconds)
                     WHERE id = $1
                     RETURNING id, name, organization_id, user_id, max_lease_seconds, created_at",
                )
                .bind(project_id.0)
                .bind(&request.name)
                .bind(
                    request
                        .max_lease_seconds
                        .map(|seconds| i32::try_from(seconds).unwrap_or(i32::MAX)),
                )
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::ProjectNotFound)?;
                let response = ProjectResponse::try_from(row)?;
                let event = NewEvent::new(
                    "project",
                    response.id.0,
                    "io.magentos.project.updated.v1",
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

    /// Lists projects oldest first, optionally filtered by direct owner or tag.
    pub async fn list_projects(
        &self,
        organization_id: Option<OrganizationId>,
        user_id: Option<UserId>,
        tag: Option<&TagSelector>,
        limit: Option<u32>,
    ) -> Result<Vec<ProjectResponse>, StorageError> {
        let rows = sqlx::query_as::<_, ProjectRow>(
            "SELECT id, name, organization_id, user_id, max_lease_seconds, created_at
             FROM projects
             WHERE ($1::uuid IS NULL OR organization_id = $1)
               AND ($2::uuid IS NULL OR user_id = $2)
               AND ($3::text IS NULL OR EXISTS (
                   SELECT 1 FROM resource_tags tag
                   WHERE tag.project_id = projects.id AND tag.key = $3
                     AND ($4::text IS NULL OR tag.value = $4)
               ))
             ORDER BY created_at, id
             LIMIT $5",
        )
        .bind(organization_id.map(|id| id.0))
        .bind(user_id.map(|id| id.0))
        .bind(tag.map(|tag| tag.key.as_str()))
        .bind(tag.and_then(|tag| tag.value.as_deref()))
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(ProjectResponse::try_from).collect()
    }

    /// Registers a repository under an existing project.
    ///
    /// Repeating the same key and input returns the original repository.
    pub async fn create_repository(
        &self,
        request: CreateRepositoryRequest,
        idempotency_key: &str,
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
        let hash = request_hash(REPOSITORY_CREATE_SCOPE, &request)?;
        self.run_command(
            REPOSITORY_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, RepositoryRow>(&format!(
                    "INSERT INTO repositories
                        (id, project_id, name, git_remote_url, default_ref, connection_id)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     RETURNING {REPOSITORY_COLUMNS}"
                ))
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
                .fetch_one(&mut **transaction)
                .await?;

                let response = RepositoryResponse::try_from(row)?;
                let event = NewEvent::new(
                    "repository",
                    response.id.0,
                    "io.magentos.repository.created.v1",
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

    /// Returns a repository by its stable identifier.
    pub async fn get_repository(
        &self,
        repository_id: RepositoryId,
    ) -> Result<RepositoryResponse, StorageError> {
        let row = sqlx::query_as::<_, RepositoryRow>(&format!(
            "SELECT {REPOSITORY_COLUMNS} FROM repositories WHERE id = $1"
        ))
        .bind(repository_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::RepositoryNotFound)?;
        row.try_into()
    }

    /// Points a repository at another connection, or detaches it from any.
    ///
    /// The connection must be one the repository's project may use, the rule
    /// that governs repository creation. The change log keeps the previous
    /// connection, and the emitted event names it too. Repeating the same key
    /// and input returns the original result.
    pub async fn set_repository_connection(
        &self,
        repository_id: RepositoryId,
        request: SetRepositoryConnectionRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RepositoryResponse, StorageError> {
        let hash = request_hash(REPOSITORY_SET_CONNECTION_SCOPE, &(repository_id, &request))?;
        self.run_command(
            REPOSITORY_SET_CONNECTION_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let (project_id, previous_connection_id) =
                    sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
                        "SELECT project_id, connection_id FROM repositories
                         WHERE id = $1 FOR UPDATE",
                    )
                    .bind(repository_id.0)
                    .fetch_optional(&mut **transaction)
                    .await?
                    .ok_or(StorageError::RepositoryNotFound)?;
                if let Some(connection_id) = request.connection_id {
                    // Checked under the repository lock so that the decision and
                    // the write see the same project.
                    let usable = sqlx::query_scalar::<_, bool>(
                        "SELECT COALESCE(
                             connection.project_id = project.id
                             OR connection.user_id = project.user_id
                             OR connection.organization_id = project.organization_id,
                             FALSE)
                         FROM connections connection
                         JOIN projects project ON project.id = $2
                         WHERE connection.id = $1",
                    )
                    .bind(connection_id.0)
                    .bind(project_id)
                    .fetch_optional(&mut **transaction)
                    .await?
                    .ok_or(StorageError::ConnectionNotFound)?;
                    if !usable {
                        return Err(StorageError::ConnectionNotUsable);
                    }
                }
                let row = sqlx::query_as::<_, RepositoryRow>(&format!(
                    "UPDATE repositories SET connection_id = $2 WHERE id = $1
                     RETURNING {REPOSITORY_COLUMNS}"
                ))
                .bind(repository_id.0)
                .bind(request.connection_id.map(|id| id.0))
                .fetch_one(&mut **transaction)
                .await?;

                let response = RepositoryResponse::try_from(row)?;
                let event = NewEvent::new(
                    "repository",
                    response.id.0,
                    "io.magentos.repository.connection_changed.v1",
                    &Audited::new(
                        actor,
                        &RepositoryConnectionChanged {
                            previous_connection_id: previous_connection_id.map(ConnectionId),
                            repository: &response,
                        },
                    ),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Lists repositories oldest first, optionally filtered by project or tag.
    pub async fn list_repositories(
        &self,
        project_id: Option<ProjectId>,
        tag: Option<&TagSelector>,
        limit: Option<u32>,
    ) -> Result<Vec<RepositoryResponse>, StorageError> {
        let rows = sqlx::query_as::<_, RepositoryRow>(&format!(
            "SELECT {REPOSITORY_COLUMNS}
             FROM repositories
             WHERE ($1::uuid IS NULL OR project_id = $1)
               AND ($2::text IS NULL OR EXISTS (
                   SELECT 1 FROM resource_tags tag
                   WHERE tag.repository_id = repositories.id AND tag.key = $2
                     AND ($3::text IS NULL OR tag.value = $3)
               ))
             ORDER BY created_at, id
             LIMIT $4"
        ))
        .bind(project_id.map(|id| id.0))
        .bind(tag.map(|tag| tag.key.as_str()))
        .bind(tag.and_then(|tag| tag.value.as_deref()))
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(RepositoryResponse::try_from).collect()
    }

    /// Creates a ready task against an immutable Git baseline.
    ///
    /// The repository must exist. An optional tracker link must use a
    /// connection that the repository's project may use, the same rule that
    /// governs repository connections. Repeating the same key and input
    /// returns the original task.
    pub async fn create_task(
        &self,
        request: CreateTaskRequest,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        validate_create_task(&request).map_err(StorageError::InvalidRequest)?;
        self.check_new_task(&request).await?;
        let hash = request_hash(TASK_CREATE_SCOPE, &request)?;
        self.run_command(
            TASK_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let (response, event) = insert_task(transaction, request).await?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Checks what a new task names before its transaction: the repository
    /// exists, the tracker link's connection is usable by its project, and the
    /// assigned agent may take its tasks.
    pub(crate) async fn check_new_task(
        &self,
        request: &CreateTaskRequest,
    ) -> Result<(), StorageError> {
        let project_id = repository_project_id(&self.pool, request.repository_id.0)
            .await?
            .ok_or(StorageError::RepositoryNotFound)?;
        if let Some(link) = request.external_link.as_ref()
            && !connection_usable_by_project(&self.pool, link.connection_id.0, project_id).await?
        {
            return Err(StorageError::ConnectionNotUsable);
        }
        if let Some(agent) = request.assigned_agent_id
            && !agent_assignable(&self.pool, agent, project_id).await?
        {
            return Err(StorageError::AgentNotAssignable);
        }
        if let Some(parent) = request.parent_task_id {
            check_parent(&self.pool, parent, request.repository_id).await?;
        }
        Ok(())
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
        agent: AgentPrincipal,
        request: ClaimTaskRequest,
        idempotency_key: &str,
    ) -> Result<ClaimTaskResponse, StorageError> {
        if request.requested_lease_seconds == Some(0) {
            return Err(StorageError::InvalidLeaseDuration);
        }

        let hash = request_hash(TASK_CLAIM_SCOPE, &(task_id, agent.agent_id, &request))?;
        self.run_command(
            TASK_CLAIM_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let (response, event) =
                    claim_locked(transaction, task_id, agent, request.requested_lease_seconds)
                        .await?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Extends a lease that the caller still holds.
    ///
    /// The request must carry the fencing epoch issued by the claim. A
    /// superseded epoch is rejected, as is a lease that already expired in
    /// PostgreSQL time: an expired lease may be claimed by anyone and is never
    /// revived. The epoch is unchanged by a renewal.
    pub async fn renew_task(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: RenewTaskRequest,
        idempotency_key: &str,
    ) -> Result<ClaimTaskResponse, StorageError> {
        if request.requested_lease_seconds == Some(0) {
            return Err(StorageError::InvalidLeaseDuration);
        }

        let hash = request_hash(TASK_RENEW_SCOPE, &(task_id, agent.agent_id, &request))?;
        self.run_command(
            TASK_RENEW_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                ensure_task_in_project(transaction, task_id, agent.project_id).await?;
                let task = lock_task(transaction, task_id).await?;
                let now = database_now(transaction).await?;
                let lease = current_lease(transaction, task_id).await?;
                let lease = verify_lease_holder(lease, agent.agent_id.0, request.lease_epoch)?;

                if !task.status.can_renew() {
                    return Err(StorageError::LeaseNotHeld);
                }
                if lease.expires_at <= now {
                    return Err(StorageError::LeaseExpired);
                }

                let max_lease_seconds = project_lease_cap(transaction, agent.project_id).await?;
                let lease_seconds =
                    granted_lease_seconds(request.requested_lease_seconds, max_lease_seconds);
                let expires_at = now + Duration::seconds(i64::from(lease_seconds));
                sqlx::query(
                    "UPDATE leases SET expires_at = $3, renewed_at = $4
                     WHERE resource_type = $1 AND resource_id = $2",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .bind(expires_at)
                .bind(now)
                .execute(&mut **transaction)
                .await?;

                let response = ClaimTaskResponse {
                    task_id,
                    status: task.status.as_str().to_owned(),
                    lease_epoch: lease.epoch,
                    expires_at,
                    max_lease_seconds,
                    renew_before: Some(renew_before(expires_at, lease_seconds)),
                };
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    TASK_LEASE_RENEWED,
                    &TaskLeaseRenewed {
                        task_id,
                        agent_id: agent.agent_id,
                        lease_epoch: lease.epoch,
                        expires_at,
                    },
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Gives a claimed task back so that another agent can claim it.
    ///
    /// The request must carry the fencing epoch issued by the claim. The lease
    /// row is kept with its expiry set to now, so the next claim continues the
    /// epoch sequence instead of restarting it. A holder whose lease lapsed but
    /// was not yet taken over may still release it.
    pub async fn release_task(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: ReleaseTaskRequest,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        self.release(task_id, Some(agent), request, idempotency_key)
            .await
    }

    /// Takes a task back from its holder on the operator's behalf, such as
    /// from an agent that stopped working without releasing it.
    ///
    /// The epoch fences the release like an agent's: it must be the current
    /// lease's, so an operator acting on a stale view cannot release a newer
    /// holder's lease. The change log attributes the release to the operator.
    pub async fn release_task_as_operator(
        &self,
        task_id: TaskId,
        request: ReleaseTaskRequest,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        self.release(task_id, None, request, idempotency_key).await
    }

    /// Releases a task's lease: the holder's own when `agent` is set, any
    /// holder's for the operator.
    async fn release(
        &self,
        task_id: TaskId,
        agent: Option<AgentPrincipal>,
        request: ReleaseTaskRequest,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        let releaser = agent.map(|agent| agent.agent_id);
        let hash = request_hash(TASK_RELEASE_SCOPE, &(task_id, releaser, &request))?;
        self.run_command(
            TASK_RELEASE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                if let Some(agent) = agent {
                    ensure_task_in_project(transaction, task_id, agent.project_id).await?;
                }
                let task = lock_task(transaction, task_id).await?;
                let now = database_now(transaction).await?;
                let lease = current_lease(transaction, task_id).await?;
                let lease = match agent {
                    Some(agent) => {
                        verify_lease_holder(lease, agent.agent_id.0, request.lease_epoch)?
                    }
                    None => verify_lease_epoch(lease, request.lease_epoch)?,
                };

                if !task.status.can_release() {
                    return Err(StorageError::LeaseNotHeld);
                }

                sqlx::query(
                    "UPDATE leases SET expires_at = LEAST(expires_at, $3),
                         ended_at = COALESCE(ended_at, $3),
                         ending = COALESCE(ending, 'released')
                     WHERE resource_type = $1 AND resource_id = $2",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .bind(now)
                .execute(&mut **transaction)
                .await?;

                // A discussion given back closes, and nobody takes it again;
                // a ticket it proposed may still be accepted.
                let row = sqlx::query_as::<_, TaskRow>(
                    "UPDATE tasks
                     SET status = CASE WHEN kind = 'discussion' THEN $3 ELSE $1 END,
                         version = version + 1
                     WHERE id = $2
                     RETURNING id, repository_id, title, base_sha, status, version, created_at,
                               attempts, max_attempts, description, priority,
                               assigned_agent_id, kind, parent_task_id",
                )
                .bind(TaskStatus::Ready.as_str())
                .bind(task_id.0)
                .bind(TaskStatus::Cancelled.as_str())
                .fetch_one(&mut **transaction)
                .await?;

                let response = TaskResponse::from(row);
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    TASK_RELEASED,
                    &TaskReleased {
                        task_id,
                        agent_id: AgentId(lease.holder_id),
                        lease_epoch: lease.epoch,
                        released_by: if agent.is_some() {
                            ReleasedBy::Agent
                        } else {
                            ReleasedBy::Operator
                        },
                    },
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Returns a task with the authority chain that governs it.
    ///
    /// The chain is task, repository, project, direct owner, and the
    /// repository's Git connection. Credential material is never read. With a
    /// `project` scope, a task of another project is reported as not found, so
    /// an agent cannot learn that it exists.
    pub async fn get_task(
        &self,
        task_id: TaskId,
        project: Option<ProjectId>,
    ) -> Result<TaskDetailResponse, StorageError> {
        let row = sqlx::query_as::<_, TaskDetailRow>(
            "SELECT task.id, task.repository_id, task.title, task.base_sha, task.status,
                    task.version, task.created_at, task.attempts, task.max_attempts,
                    task.description, task.priority, task.assigned_agent_id, task.kind,
                    task.parent_task_id,
                    project.id AS project_id,
                    project.organization_id, project.user_id,
                    repository.git_remote_url, repository.default_ref,
                    repository.connection_id AS repository_connection_id,
                    lease.holder_id AS lease_holder_id,
                    lease.epoch AS lease_epoch,
                    lease.expires_at AS lease_expires_at,
                    lease.holder_harness AS lease_holder_harness,
                    lease.holder_model AS lease_holder_model,
                    lease.renewed_at AS lease_renewed_at,
                    link.provider AS link_provider,
                    link.connection_id AS link_connection_id,
                    link.external_id AS link_external_id,
                    link.url AS link_url
             FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             JOIN projects project ON project.id = repository.project_id
             LEFT JOIN leases lease
                    ON lease.resource_type = $2 AND lease.resource_id = task.id
             LEFT JOIN task_external_links link ON link.task_id = task.id
             WHERE task.id = $1 AND ($3::uuid IS NULL OR project.id = $3)",
        )
        .bind(task_id.0)
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(project.map(|id| id.0))
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::TaskNotFound)?;
        let mut detail = TaskDetailResponse::try_from(row)?;
        detail.history = tasks::task_history(&self.pool, task_id).await?;
        detail.requirements = sqlx::query_as::<_, (String, String)>(
            "SELECT key, value FROM resource_tags
             WHERE task_id = $1
               AND (starts_with(key, 'io.magentos.task.requires.')
                    OR starts_with(key, 'requires.'))",
        )
        .bind(task_id.0)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .collect();
        detail.reservation = placement::reservation_of(&self.pool, task_id).await?;
        detail.verifies = sqlx::query_as::<_, (Uuid, String, String, Uuid)>(
            "SELECT change.id, change.result_sha, change.branch, change.proposed_by
             FROM tasks task JOIN changes change ON change.id = task.verifies_change_id
             WHERE task.id = $1",
        )
        .bind(task_id.0)
        .fetch_optional(&self.pool)
        .await?
        .map(
            |(change_id, commit_sha, branch, proposed_by)| magentos_contracts::VerifiedChange {
                change_id: magentos_contracts::ChangeId(change_id),
                commit_sha,
                branch,
                proposed_by: AgentId(proposed_by),
            },
        );
        Ok(detail)
    }

    /// Lists tasks oldest first, optionally filtered by project, repository,
    /// state, and tag.
    ///
    /// The limit defaults to 50 and is capped at 200.
    pub async fn list_tasks(
        &self,
        project: Option<ProjectId>,
        filter: &TaskListFilter,
    ) -> Result<TaskPage, StorageError> {
        let limit = filter
            .limit
            .unwrap_or(DEFAULT_TASK_LIST_LIMIT)
            .clamp(1, MAX_TASK_LIST_LIMIT);
        let tag = filter.tag.as_ref();
        // One row more than the page tells whether another page follows.
        let mut rows = sqlx::query_as::<_, TaskListRow>(&format!(
            "SELECT tasks.id, repository_id, title, base_sha, status, version, created_at,
                    attempts, max_attempts, {TASK_DESCRIPTION_EXCERPT}, priority, assigned_agent_id, kind,
                    parent_task_id,
                    lease.holder_id AS lease_holder_id,
                    lease.epoch AS lease_epoch,
                    lease.expires_at AS lease_expires_at,
                    lease.holder_harness AS lease_holder_harness,
                    lease.holder_model AS lease_holder_model,
                    lease.renewed_at AS lease_renewed_at
             FROM tasks
             LEFT JOIN leases lease
                    ON lease.resource_type = $7 AND lease.resource_id = tasks.id
             WHERE ($1::uuid IS NULL OR repository_id = $1)
               AND ($2::text IS NULL OR status = $2)
               AND ($3::text IS NULL OR EXISTS (
                   SELECT 1 FROM resource_tags tag
                   WHERE tag.task_id = tasks.id AND tag.key = $3
                     AND ($4::text IS NULL OR tag.value = $4)
               ))
               AND ($6::uuid IS NULL OR repository_id IN (
                   SELECT id FROM repositories WHERE project_id = $6
               ))
               AND ($8::uuid IS NULL OR repository_id IN (
                   SELECT id FROM repositories WHERE project_id = $8
               ))
               AND ($9::timestamptz IS NULL OR (created_at, tasks.id) > ($9, $10::uuid))
               AND kind = $11
               AND ($12::uuid IS NULL OR parent_task_id = $12)
             ORDER BY created_at, tasks.id
             LIMIT $5",
        ))
        .bind(filter.repository_id.map(|id| id.0))
        .bind(filter.status.map(TaskStatus::as_str))
        .bind(tag.map(|tag| tag.key.as_str()))
        .bind(tag.and_then(|tag| tag.value.as_deref()))
        .bind(i64::from(limit) + 1)
        .bind(project.map(|id| id.0))
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(filter.project_id.map(|id| id.0))
        .bind(filter.after.map(|cursor| cursor.created_at))
        .bind(filter.after.map(|cursor| cursor.id.0))
        .bind(filter.kind.unwrap_or_default().as_str())
        .bind(filter.parent.map(|parent| parent.0))
        .fetch_all(&self.pool)
        .await?;
        let more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let tasks: Vec<TaskListItem> = rows.into_iter().map(TaskListItem::from).collect();
        let next = more.then(|| tasks.last()).flatten().map(|item| TaskCursor {
            created_at: item.task.created_at,
            id: item.task.id,
        });
        Ok(TaskPage { tasks, next })
    }

    /// Deletes an organization and, when requested, its owned resource context.
    pub async fn delete_organization(
        &self,
        id: OrganizationId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(
            ResourceKind::Organization,
            id.0,
            force,
            key,
            ORGANIZATION_DELETE_SCOPE,
        )
        .await
    }

    /// Deletes a user and, when requested, its owned resource context.
    pub async fn delete_user(
        &self,
        id: UserId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(ResourceKind::User, id.0, force, key, USER_DELETE_SCOPE)
            .await
    }

    /// Deletes a project and, when requested, its owned resource context.
    pub async fn delete_project(
        &self,
        id: ProjectId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(
            ResourceKind::Project,
            id.0,
            force,
            key,
            PROJECT_DELETE_SCOPE,
        )
        .await
    }

    /// Deletes a repository and, when requested, its tasks.
    pub async fn delete_repository(
        &self,
        id: RepositoryId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(
            ResourceKind::Repository,
            id.0,
            force,
            key,
            REPOSITORY_DELETE_SCOPE,
        )
        .await
    }

    /// Deletes a connection and safely detaches its references when forced.
    pub async fn delete_connection(
        &self,
        id: ConnectionId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(
            ResourceKind::Connection,
            id.0,
            force,
            key,
            CONNECTION_DELETE_SCOPE,
        )
        .await
    }

    /// Deletes a task and its coordination records when forced.
    pub async fn delete_task(
        &self,
        id: TaskId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(ResourceKind::Task, id.0, force, key, TASK_DELETE_SCOPE)
            .await
    }

    async fn delete_resource(
        &self,
        resource: ResourceKind,
        id: Uuid,
        force: bool,
        key: &str,
        scope: &'static str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        let hash = request_hash(scope, &(id, force))?;
        self.run_command(scope, key, &hash, 200, async |transaction| {
            let exists = sqlx::query_scalar::<_, bool>(&format!(
                "SELECT EXISTS(SELECT 1 FROM {} WHERE id = $1 FOR UPDATE)",
                resource.path()
            ))
            .bind(id)
            .fetch_one(&mut **transaction)
            .await?;
            if !exists {
                return Err(not_found(resource));
            }
            let has_dependents = has_dependents(transaction, resource, id).await?;
            if has_dependents && !force {
                return Err(StorageError::ResourceHasDependents);
            }
            if force {
                remove_dependents(transaction, resource, id).await?;
            }
            let affected = sqlx::query(&format!("DELETE FROM {} WHERE id = $1", resource.path()))
                .bind(id)
                .execute(&mut **transaction)
                .await?
                .rows_affected();
            if affected != 1 {
                return Err(not_found(resource));
            }
            sqlx::query(
                "DELETE FROM encrypted_secrets secret WHERE NOT EXISTS (SELECT 1 FROM connections WHERE secret_id=secret.id)
                 AND NOT EXISTS (SELECT 1 FROM oauth_authorizations WHERE code_verifier_secret_id=secret.id)
                 AND NOT EXISTS (SELECT 1 FROM oauth_provider_configurations WHERE client_secret_id=secret.id)",
            ).execute(&mut **transaction).await?;
            let response = DeleteResourceResponse { resource, id, forced: force };
            let event = NewEvent::new(
                resource.aggregate_type(), id, "io.magentos.resource.deleted.v1", &response,
            )?;
            Ok(Executed { response, events: vec![event] })
        }).await
    }

    /// Returns the ownership context below a resource without credential material.
    pub async fn resource_tree(
        &self,
        resource: ResourceKind,
        id: Uuid,
    ) -> Result<ResourceTreeResponse, StorageError> {
        let root = self
            .tree_node(resource, id)
            .await?
            .ok_or_else(|| not_found(resource))?;
        Ok(ResourceTreeResponse {
            root: self.populate_tree(root).await?,
        })
    }

    async fn tree_node(
        &self,
        resource: ResourceKind,
        id: Uuid,
    ) -> Result<Option<ResourceTreeNode>, StorageError> {
        let row = match resource {
            ResourceKind::Organization => {
                sqlx::query_as::<_, (Uuid, String)>(
                    "SELECT id, name FROM organizations WHERE id=$1",
                )
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
            }
            ResourceKind::User => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM users WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
            ResourceKind::Project => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM projects WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
            ResourceKind::Repository => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM repositories WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
            ResourceKind::Connection => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM connections WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
            ResourceKind::Task => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, title FROM tasks WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
            ResourceKind::Group => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM groups WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
            ResourceKind::Agent => {
                sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM agents WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?
            }
        };
        Ok(row.map(|(id, name)| ResourceTreeNode {
            resource,
            id,
            name,
            children: Vec::new(),
        }))
    }

    async fn populate_tree(
        &self,
        mut node: ResourceTreeNode,
    ) -> Result<ResourceTreeNode, StorageError> {
        let children: Vec<(ResourceKind, Uuid)> = match node.resource {
            ResourceKind::Organization => sqlx::query_as::<_, (Uuid,)>(
                "SELECT id FROM projects WHERE organization_id=$1 ORDER BY created_at,id",
            )
            .bind(node.id)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|(id,)| (ResourceKind::Project, id))
            .chain(
                sqlx::query_as::<_, (Uuid,)>(
                    "SELECT id FROM connections WHERE organization_id=$1 ORDER BY created_at,id",
                )
                .bind(node.id)
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .map(|(id,)| (ResourceKind::Connection, id)),
            )
            .chain(
                sqlx::query_as::<_, (Uuid,)>(
                    "SELECT id FROM groups WHERE organization_id=$1 AND parent_group_id IS NULL ORDER BY created_at,id",
                )
                .bind(node.id)
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .map(|(id,)| (ResourceKind::Group, id)),
            )
            .collect(),
            ResourceKind::User => sqlx::query_as::<_, (Uuid,)>(
                "SELECT id FROM projects WHERE user_id=$1 ORDER BY created_at,id",
            )
            .bind(node.id)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|(id,)| (ResourceKind::Project, id))
            .chain(
                sqlx::query_as::<_, (Uuid,)>(
                    "SELECT id FROM connections WHERE user_id=$1 ORDER BY created_at,id",
                )
                .bind(node.id)
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .map(|(id,)| (ResourceKind::Connection, id)),
            )
            .collect(),
            ResourceKind::Project => sqlx::query_as::<_, (Uuid,)>(
                "SELECT id FROM repositories WHERE project_id=$1 ORDER BY created_at,id",
            )
            .bind(node.id)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|(id,)| (ResourceKind::Repository, id))
            .chain(
                sqlx::query_as::<_, (Uuid,)>(
                    "SELECT id FROM connections WHERE project_id=$1 ORDER BY created_at,id",
                )
                .bind(node.id)
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .map(|(id,)| (ResourceKind::Connection, id)),
            )
            .collect(),
            ResourceKind::Repository => sqlx::query_as::<_, (Uuid,)>(
                "SELECT id FROM tasks WHERE repository_id=$1 ORDER BY created_at,id",
            )
            .bind(node.id)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|(id,)| (ResourceKind::Task, id))
            .collect(),
            ResourceKind::Group => sqlx::query_as::<_, (Uuid,)>(
                "SELECT id FROM groups WHERE parent_group_id=$1 ORDER BY created_at,id",
            )
            .bind(node.id)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|(id,)| (ResourceKind::Group, id))
            .collect(),
            ResourceKind::Connection | ResourceKind::Task | ResourceKind::Agent => Vec::new(),
        };
        for (resource, id) in children {
            let child = self
                .tree_node(resource, id)
                .await?
                .expect("selected child exists");
            node.children
                .push(Box::pin(self.populate_tree(child)).await?);
        }
        Ok(node)
    }
}

fn list_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT)
}

fn not_found(resource: ResourceKind) -> StorageError {
    match resource {
        ResourceKind::Organization => StorageError::OrganizationNotFound,
        ResourceKind::User => StorageError::UserNotFound,
        ResourceKind::Project => StorageError::ProjectNotFound,
        ResourceKind::Repository => StorageError::RepositoryNotFound,
        ResourceKind::Connection => StorageError::ConnectionNotFound,
        ResourceKind::Task => StorageError::TaskNotFound,
        ResourceKind::Group => StorageError::GroupNotFound,
        ResourceKind::Agent => StorageError::AgentNotFound,
    }
}

async fn has_dependents(
    transaction: &mut Transaction<'_, Postgres>,
    resource: ResourceKind,
    id: Uuid,
) -> Result<bool, StorageError> {
    let query = match resource {
        ResourceKind::Organization => {
            "SELECT EXISTS(SELECT 1 FROM projects WHERE organization_id=$1 UNION ALL SELECT 1 FROM secrets WHERE organization_id=$1 UNION ALL SELECT 1 FROM variables WHERE organization_id=$1 UNION ALL SELECT 1 FROM environments WHERE organization_id=$1 UNION ALL SELECT 1 FROM connections WHERE organization_id=$1 UNION ALL SELECT 1 FROM oauth_authorizations WHERE organization_id=$1 UNION ALL SELECT 1 FROM groups WHERE organization_id=$1)"
        }
        ResourceKind::User => {
            "SELECT EXISTS(SELECT 1 FROM projects WHERE user_id=$1 UNION ALL SELECT 1 FROM secrets WHERE user_id=$1 UNION ALL SELECT 1 FROM variables WHERE user_id=$1 UNION ALL SELECT 1 FROM environments WHERE user_id=$1 UNION ALL SELECT 1 FROM connections WHERE user_id=$1 UNION ALL SELECT 1 FROM oauth_authorizations WHERE user_id=$1 UNION ALL SELECT 1 FROM agents WHERE owner_id=$1)"
        }
        ResourceKind::Project => {
            "SELECT EXISTS(SELECT 1 FROM repositories WHERE project_id=$1 UNION ALL SELECT 1 FROM secrets WHERE project_id=$1 UNION ALL SELECT 1 FROM variables WHERE project_id=$1 UNION ALL SELECT 1 FROM environments WHERE project_id=$1 UNION ALL SELECT 1 FROM connections WHERE project_id=$1 UNION ALL SELECT 1 FROM oauth_authorizations WHERE project_id=$1 UNION ALL SELECT 1 FROM agents WHERE project_id=$1)"
        }
        ResourceKind::Repository => {
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE repository_id=$1 UNION ALL SELECT 1 FROM secrets WHERE repository_id=$1 UNION ALL SELECT 1 FROM variables WHERE repository_id=$1 UNION ALL SELECT 1 FROM environments WHERE repository_id=$1)"
        }
        ResourceKind::Connection => {
            "SELECT EXISTS(SELECT 1 FROM repositories WHERE connection_id=$1 UNION ALL SELECT 1 FROM task_external_links WHERE connection_id=$1)"
        }
        ResourceKind::Task => {
            "SELECT EXISTS(SELECT 1 FROM task_external_links WHERE task_id=$1 UNION ALL SELECT 1 FROM task_dependencies WHERE task_id=$1 OR depends_on_task_id=$1 UNION ALL SELECT 1 FROM leases WHERE resource_type='task' AND resource_id=$1 UNION ALL SELECT 1 FROM changes WHERE task_id=$1)"
        }
        ResourceKind::Group => {
            "SELECT EXISTS(SELECT 1 FROM groups WHERE parent_group_id=$1 UNION ALL SELECT 1 FROM group_members WHERE group_id=$1)"
        }
        ResourceKind::Agent => "SELECT EXISTS(SELECT 1 FROM agent_tokens WHERE agent_id=$1)",
    };
    Ok(sqlx::query_scalar(query)
        .bind(id)
        .fetch_one(&mut **transaction)
        .await?)
}

async fn remove_dependents(
    transaction: &mut Transaction<'_, Postgres>,
    resource: ResourceKind,
    id: Uuid,
) -> Result<(), StorageError> {
    let task_predicate = match resource {
        ResourceKind::Organization => {
            "repository_id IN (SELECT repository.id FROM repositories repository JOIN projects project ON project.id=repository.project_id WHERE project.organization_id=$1)"
        }
        ResourceKind::User => {
            "repository_id IN (SELECT repository.id FROM repositories repository JOIN projects project ON project.id=repository.project_id WHERE project.user_id=$1)"
        }
        ResourceKind::Project => {
            "repository_id IN (SELECT id FROM repositories WHERE project_id=$1)"
        }
        ResourceKind::Repository => "repository_id=$1",
        ResourceKind::Task => "id=$1",
        ResourceKind::Connection | ResourceKind::Group | ResourceKind::Agent => "",
    };
    if !matches!(
        resource,
        ResourceKind::Connection | ResourceKind::Group | ResourceKind::Agent
    ) {
        let task_ids = format!("SELECT id FROM tasks WHERE {task_predicate}");
        let mut queries = vec![
            format!(
                "DELETE FROM task_dependencies WHERE task_id IN ({task_ids}) OR depends_on_task_id IN ({task_ids})"
            ),
            format!("DELETE FROM task_external_links WHERE task_id IN ({task_ids})"),
            format!("DELETE FROM changes WHERE task_id IN ({task_ids})"),
            format!(
                "DELETE FROM leases WHERE resource_type='task' AND resource_id IN ({task_ids})"
            ),
        ];
        // Deleting a task is `delete_resource`'s own last step: removing the row
        // here too would leave it nothing to delete and fail as "not found".
        if resource != ResourceKind::Task {
            queries.push(format!("DELETE FROM tasks WHERE {task_predicate}"));
        }
        for query in queries {
            sqlx::query(&query)
                .bind(id)
                .execute(&mut **transaction)
                .await?;
        }
    }
    match resource {
        ResourceKind::Organization | ResourceKind::User | ResourceKind::Project => {
            let owner_column = match resource {
                ResourceKind::Organization => "organization_id",
                ResourceKind::User => "user_id",
                ResourceKind::Project => "project_id",
                _ => unreachable!(),
            };
            let project_filter = match resource {
                ResourceKind::Organization => "organization_id=$1",
                ResourceKind::User => "user_id=$1",
                ResourceKind::Project => "id=$1",
                _ => unreachable!(),
            };
            let connection_ids = match resource {
                ResourceKind::Project => {
                    "SELECT id FROM connections WHERE project_id=$1".to_owned()
                }
                _ => format!(
                    "SELECT id FROM connections WHERE {owner_column}=$1 OR project_id IN (SELECT id FROM projects WHERE {project_filter})"
                ),
            };
            // The API deleted their values from the vault before this
            // command (see `Store::secrets_under`).
            for table in ["secrets", "variables", "environments"] {
                sqlx::query(&format!("DELETE FROM {table} WHERE {owner_column}=$1 OR project_id IN (SELECT id FROM projects WHERE {project_filter}) OR repository_id IN (SELECT id FROM repositories WHERE project_id IN (SELECT id FROM projects WHERE {project_filter}))"))
                    .bind(id).execute(&mut **transaction).await?;
            }
            sqlx::query(&format!("DELETE FROM oauth_authorizations WHERE {owner_column}=$1 OR project_id IN (SELECT id FROM projects WHERE {project_filter})"))
                .bind(id).execute(&mut **transaction).await?;
            sqlx::query(&format!("UPDATE repositories SET connection_id=NULL WHERE connection_id IN ({connection_ids})"))
                .bind(id).execute(&mut **transaction).await?;
            sqlx::query(&format!(
                "DELETE FROM task_external_links WHERE connection_id IN ({connection_ids})"
            ))
            .bind(id)
            .execute(&mut **transaction)
            .await?;
            sqlx::query(&format!(
                "DELETE FROM connections WHERE id IN ({connection_ids})"
            ))
            .bind(id)
            .execute(&mut **transaction)
            .await?;
            // A person's own agents go with them: no one else may see their
            // work, so they cannot be left to their projects.
            let owned_agents = if resource == ResourceKind::User {
                " OR owner_id=$1"
            } else {
                ""
            };
            let agent_ids = format!(
                "SELECT id FROM agents WHERE project_id IN (SELECT id FROM projects WHERE {project_filter}){owned_agents}"
            );
            sqlx::query(&format!(
                "DELETE FROM agent_tokens WHERE agent_id IN ({agent_ids})"
            ))
            .bind(id)
            .execute(&mut **transaction)
            .await?;
            sqlx::query(&format!("DELETE FROM agents WHERE id IN ({agent_ids})"))
                .bind(id)
                .execute(&mut **transaction)
                .await?;
            if resource == ResourceKind::Organization {
                sqlx::query("DELETE FROM groups WHERE organization_id=$1")
                    .bind(id)
                    .execute(&mut **transaction)
                    .await?;
            }
            if resource != ResourceKind::Project {
                sqlx::query(&format!("DELETE FROM repositories WHERE project_id IN (SELECT id FROM projects WHERE {project_filter})"))
                    .bind(id).execute(&mut **transaction).await?;
                sqlx::query(&format!("DELETE FROM projects WHERE {project_filter}"))
                    .bind(id)
                    .execute(&mut **transaction)
                    .await?;
            } else {
                sqlx::query("DELETE FROM repositories WHERE project_id=$1")
                    .bind(id)
                    .execute(&mut **transaction)
                    .await?;
            }
        }
        ResourceKind::Connection => {
            sqlx::query("UPDATE repositories SET connection_id=NULL WHERE connection_id=$1")
                .bind(id)
                .execute(&mut **transaction)
                .await?;
            sqlx::query("DELETE FROM task_external_links WHERE connection_id=$1")
                .bind(id)
                .execute(&mut **transaction)
                .await?;
        }
        ResourceKind::Group => {
            sqlx::query(
                "WITH RECURSIVE subtree AS (
                     SELECT id FROM groups WHERE parent_group_id=$1
                     UNION ALL
                     SELECT child.id FROM groups child
                     JOIN subtree ON child.parent_group_id = subtree.id
                 )
                 DELETE FROM groups WHERE id IN (SELECT id FROM subtree)",
            )
            .bind(id)
            .execute(&mut **transaction)
            .await?;
        }
        ResourceKind::Agent => {
            sqlx::query("DELETE FROM agent_tokens WHERE agent_id=$1")
                .bind(id)
                .execute(&mut **transaction)
                .await?;
        }
        ResourceKind::Repository => {
            // The API deleted the values of its secrets from the vault first.
            for table in ["secrets", "variables", "environments"] {
                sqlx::query(&format!("DELETE FROM {table} WHERE repository_id=$1"))
                    .bind(id)
                    .execute(&mut **transaction)
                    .await?;
            }
        }
        ResourceKind::Task => {}
    }
    sqlx::query(
        "DELETE FROM encrypted_secrets secret WHERE NOT EXISTS (SELECT 1 FROM connections WHERE secret_id=secret.id)
         AND NOT EXISTS (SELECT 1 FROM oauth_authorizations WHERE code_verifier_secret_id=secret.id)
         AND NOT EXISTS (SELECT 1 FROM oauth_provider_configurations WHERE client_secret_id=secret.id)",
    ).execute(&mut **transaction).await?;
    Ok(())
}

/// Reads PostgreSQL's transaction timestamp, the authority for lease expiry.
async fn database_now(
    transaction: &mut Transaction<'_, Postgres>,
) -> Result<DateTime<Utc>, StorageError> {
    Ok(sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut **transaction)
        .await?)
}

/// A task row locked for the rest of the transaction.
struct LockedTask {
    repository_id: Uuid,
    status: TaskStatus,
    base_sha: String,
    attempts: i32,
    max_attempts: i32,
    assigned_agent_id: Option<Uuid>,
    /// Whether the task is a discussion, worked read-only.
    discussion: bool,
}

/// Claims `task_id` for `agent` inside the caller's transaction, after every
/// check a claim makes: the task is in the agent's project, claimable, not
/// waiting on a prerequisite, not under a live lease, and has attempts left.
///
/// Returns the lease and the `claimed` event, for the caller to record.
pub(crate) async fn claim_locked(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    agent: AgentPrincipal,
    requested_lease_seconds: Option<u32>,
) -> Result<(ClaimTaskResponse, NewEvent), StorageError> {
    ensure_task_in_project(transaction, task_id, agent.project_id).await?;
    let task = lock_task(transaction, task_id).await?;
    let now = database_now(transaction).await?;
    let current_lease = current_lease(transaction, task_id).await?;

    if !task.status.can_claim() {
        return Err(StorageError::TaskNotClaimable);
    }
    if task
        .assigned_agent_id
        .is_some_and(|assigned| assigned != agent.agent_id.0)
    {
        return Err(StorageError::TaskAssignedElsewhere);
    }
    duties::ensure_kind_allowed(transaction, task_id.0, agent).await?;
    next::ensure_verification_matches(transaction, task_id, agent).await?;
    if dependencies::waits(transaction, task_id).await? {
        return Err(StorageError::TaskWaitsOnDependencies);
    }

    // An unexpired lease excludes every claimant, its holder
    // included: the holder extends it through `renew_task`.
    if let Some(lease) = current_lease.as_ref()
        && lease.expires_at > now
    {
        return Err(StorageError::TaskAlreadyClaimed);
    }

    if task.attempts >= task.max_attempts {
        return Err(StorageError::RetryBudgetExhausted);
    }

    // A holder that stopped renewing ended its attempt by lapsing; record it
    // before the next attempt starts, unless the sweep already did.
    if let Some(lease) = current_lease.as_ref()
        && task.status.can_renew()
    {
        record_lapse(transaction, task_id, lease).await?;
    }

    let epoch = current_lease.map_or(1, |lease| lease.epoch + 1);
    let max_lease_seconds = project_lease_cap(transaction, agent.project_id).await?;
    let lease_seconds = granted_lease_seconds(requested_lease_seconds, max_lease_seconds);
    let expires_at = now + Duration::seconds(i64::from(lease_seconds));

    // The holder's profile is copied now: a later profile update
    // must not rewrite who produced this lease's work.
    let (holder_harness, holder_model) = sqlx::query_as::<_, (Option<String>, Option<String>)>(
        "INSERT INTO leases
                (resource_type, resource_id, holder_id, epoch, expires_at,
                 holder_harness, holder_model, renewed_at, acquired_at)
             VALUES ($1, $2, $3, $4, $5,
                     (SELECT harness FROM agents WHERE id = $3),
                     (SELECT model FROM agents WHERE id = $3), $6, $6)
             ON CONFLICT (resource_type, resource_id) DO UPDATE
             SET holder_id = EXCLUDED.holder_id,
                 acquired_at = EXCLUDED.acquired_at,
                 epoch = EXCLUDED.epoch,
                 expires_at = EXCLUDED.expires_at,
                 holder_harness = EXCLUDED.holder_harness,
                 holder_model = EXCLUDED.holder_model,
                 renewed_at = EXCLUDED.renewed_at,
                 ended_at = NULL,
                 ending = NULL
             RETURNING holder_harness, holder_model",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(task_id.0)
    .bind(agent.agent_id.0)
    .bind(epoch)
    .bind(expires_at)
    .bind(now)
    .fetch_one(&mut **transaction)
    .await?;

    sqlx::query(
        "UPDATE tasks
             SET status = $1, version = version + 1, attempts = attempts + 1
             WHERE id = $2",
    )
    .bind(TaskStatus::Claimed.as_str())
    .bind(task_id.0)
    .execute(&mut **transaction)
    .await?;
    // Whoever claims it, the task is no longer waiting for a slot.
    sqlx::query("DELETE FROM task_reservations WHERE task_id = $1")
        .bind(task_id.0)
        .execute(&mut **transaction)
        .await?;

    let response = ClaimTaskResponse {
        task_id,
        status: TaskStatus::Claimed.as_str().to_owned(),
        lease_epoch: epoch,
        expires_at,
        max_lease_seconds,
        renew_before: Some(renew_before(expires_at, lease_seconds)),
    };
    let event = NewEvent::new(
        "task",
        task_id.0,
        TASK_CLAIMED,
        &TaskClaimed {
            task_id,
            agent_id: agent.agent_id,
            harness: holder_harness,
            model: holder_model,
            lease_epoch: epoch,
            expires_at,
            repository_id: Some(RepositoryId(task.repository_id)),
            project_id: Some(agent.project_id),
            attempt: u32::try_from(task.attempts + 1).ok(),
        },
    )?;
    Ok((response, event))
}

/// Records that `lease` of `task_id` lapsed, unless its end is already
/// recorded or it has not lapsed yet; returns whether it recorded it.
///
/// The caller holds the task's lock, as every lease change does.
async fn record_lapse(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    lease: &LeaseRow,
) -> Result<bool, StorageError> {
    let lapsed = sqlx::query(
        "UPDATE leases SET ended_at = expires_at, ending = 'expired'
         WHERE resource_type = $1 AND resource_id = $2 AND epoch = $3
           AND ended_at IS NULL AND expires_at <= now()",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(task_id.0)
    .bind(lease.epoch)
    .execute(&mut **transaction)
    .await?
    .rows_affected()
        == 1;
    if lapsed {
        let event = NewEvent::new(
            "task",
            task_id.0,
            TASK_LEASE_EXPIRED,
            &TaskLeaseExpired {
                task_id,
                agent_id: AgentId(lease.holder_id),
                lease_epoch: lease.epoch,
                expired_at: lease.expires_at,
            },
        )?;
        append_event(transaction, &event).await?;
    }
    Ok(lapsed)
}

/// Refuses a task outside `project_id` as if it did not exist, so an agent
/// cannot act on, or learn about, another project's tasks.
///
/// A repository never changes project, so checking before the task lock is
/// as good as checking under it.
async fn ensure_task_in_project(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
    project_id: ProjectId,
) -> Result<(), StorageError> {
    let in_project: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             WHERE task.id = $1 AND repository.project_id = $2
         )",
    )
    .bind(task_id.0)
    .bind(project_id.0)
    .fetch_one(&mut **transaction)
    .await?;
    if in_project {
        Ok(())
    } else {
        Err(StorageError::TaskNotFound)
    }
}

async fn lock_task(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<LockedTask, StorageError> {
    let row = sqlx::query(
        "SELECT repository_id, status, base_sha, attempts, max_attempts, assigned_agent_id,
                kind IN ('discussion', 'design', 'plan', 'orchestrate') AS discussion
         FROM tasks WHERE id = $1 FOR UPDATE",
    )
    .bind(task_id.0)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(StorageError::TaskNotFound)?;

    let status = TaskStatus::parse(&row.get::<String, _>("status"))
        .map_err(|error| StorageError::InvalidTaskState(error.to_string()))?;
    Ok(LockedTask {
        repository_id: row.get("repository_id"),
        status,
        base_sha: row.get("base_sha"),
        attempts: row.get("attempts"),
        max_attempts: row.get("max_attempts"),
        assigned_agent_id: row.get("assigned_agent_id"),
        discussion: row.get("discussion"),
    })
}

/// Checks that `agent_id` holds the lease at the fencing epoch it presents.
///
/// The epoch is compared first so that a superseded holder is told its epoch
/// is stale rather than that it never held a lease.
fn verify_lease_holder(
    lease: Option<LeaseRow>,
    agent_id: Uuid,
    lease_epoch: i64,
) -> Result<LeaseRow, StorageError> {
    let lease = verify_lease_epoch(lease, lease_epoch)?;
    if lease.holder_id != agent_id {
        return Err(StorageError::LeaseNotHeld);
    }
    Ok(lease)
}

/// Checks that `lease_epoch` names the task's current lease, whoever holds it.
fn verify_lease_epoch(lease: Option<LeaseRow>, lease_epoch: i64) -> Result<LeaseRow, StorageError> {
    let lease = lease.ok_or(StorageError::LeaseNotHeld)?;
    if lease.epoch != lease_epoch {
        return Err(StorageError::StaleLeaseEpoch);
    }
    Ok(lease)
}

async fn current_lease(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<Option<LeaseRow>, StorageError> {
    Ok(sqlx::query_as::<_, LeaseRow>(
        "SELECT holder_id, epoch, expires_at, holder_harness, holder_model FROM leases
         WHERE resource_type = $1 AND resource_id = $2 FOR UPDATE",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(task_id.0)
    .fetch_optional(&mut **transaction)
    .await?)
}

/// The project's lease cap, read inside the claim or renewal that applies it,
/// so a cap changed meanwhile is seen by the next call and never half applied.
async fn project_lease_cap(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
) -> Result<u32, StorageError> {
    let cap: i32 = sqlx::query_scalar("SELECT max_lease_seconds FROM projects WHERE id = $1")
        .bind(project_id.0)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(StorageError::ProjectNotFound)?;
    u32::try_from(cap).map_err(|_| StorageError::InvalidProjectLeaseCap)
}

/// The duration a lease is granted for: what was asked, never above the cap,
/// and the cap itself when nothing was asked.
fn granted_lease_seconds(requested: Option<u32>, cap: u32) -> u32 {
    requested.map_or(cap, |seconds| seconds.min(cap))
}

fn connection_provider_name(provider: &ConnectionProvider) -> &str {
    provider.as_str()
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

fn parse_connection_auth_method(value: &str) -> Result<ConnectionAuthMethod, StorageError> {
    Ok(match value {
        "oauth" => ConnectionAuthMethod::OAuth,
        "personal_access_token" => ConnectionAuthMethod::PersonalAccessToken,
        "public" => ConnectionAuthMethod::Public,
        "https_token" => ConnectionAuthMethod::HttpsToken,
        "ssh_key" => ConnectionAuthMethod::SshKey,
        _ => return Err(StorageError::InvalidConnection),
    })
}

#[derive(Debug, Error)]
pub enum StorageError {
    /// PostgreSQL rejected or failed to execute an operation.
    #[error("database operation failed")]
    Database(#[from] sqlx::Error),
    /// Another service's event did not hold what its type promises.
    #[error("the event is not valid: {0}")]
    InvalidEvent(String),
    /// The caller may not split this task: the capability, the mode, or the
    /// lease it needs is missing.
    #[error("{0}")]
    SplitForbidden(String),
    /// The proposed split is absent.
    #[error("split proposal does not exist")]
    SplitProposalNotFound,
    /// A limit stops the split: depth, subtasks, tree size, or how often.
    #[error("{0}")]
    SplitLimit(String),
    /// The agent's duty does not take tasks of this kind.
    #[error("the agent's duty does not take `{0}` tasks")]
    DutyCannotClaim(String),
    /// The versioned document or revision is absent.
    #[error("document or revision does not exist")]
    DocumentNotFound,
    /// The document changed since the caller read it, or a proposal was
    /// already answered.
    #[error("{0}")]
    DocumentConflict(String),
    /// A scope's rules refuse the document.
    #[error("{0}")]
    DocumentRefused(String),
    /// The requested task is absent.
    #[error("task does not exist")]
    TaskNotFound,
    /// The requested change is absent.
    #[error("change does not exist")]
    ChangeNotFound,
    /// The change already ended, so it can no longer be reviewed.
    #[error("change is no longer open")]
    ChangeNotOpen,
    /// Only a failed or blocked task can be sent back to the queue.
    #[error("only a failed or blocked task can be requeued")]
    TaskNotRequeueable,
    /// No dead letter has that id.
    #[error("dead letter does not exist")]
    DeliveryNotFound,
    /// A task may not depend on itself, or on a task that already depends on it.
    #[error("the dependency would make the tasks wait on each other")]
    DependencyCycle,
    /// A task may depend only on a task of its own project.
    #[error("a task may depend only on a task of its own project")]
    DependencyAcrossProjects,
    /// The task does not depend on that task.
    #[error("dependency does not exist")]
    DependencyNotFound,
    /// The task depends on a task that has not completed.
    #[error("task waits on dependencies that have not completed")]
    TaskWaitsOnDependencies,
    /// The requested user is absent.
    #[error("user does not exist")]
    UserNotFound,
    /// The requested tenant is absent.
    #[error("tenant does not exist")]
    TenantNotFound,
    /// The requested organization is absent.
    #[error("organization does not exist")]
    OrganizationNotFound,
    /// The requested project is absent.
    #[error("project does not exist")]
    ProjectNotFound,
    /// The requested repository is absent.
    #[error("repository does not exist")]
    RepositoryNotFound,
    /// The resource has dependent records and requires an explicit force delete.
    #[error("resource has dependent records; retry with force")]
    ResourceHasDependents,
    /// The requested connection is absent.
    #[error("connection does not exist")]
    ConnectionNotFound,
    /// The requested group is absent, or is outside the required organization.
    #[error("group does not exist")]
    GroupNotFound,
    /// The user is not a direct member of the group.
    #[error("user is not a member of the group")]
    GroupMemberNotFound,
    /// The resource does not carry the requested tag.
    #[error("tag does not exist")]
    TagNotFound,
    /// The requested skill is absent.
    #[error("skill does not exist")]
    SkillNotFound,
    /// The requested instruction is absent.
    #[error("instruction does not exist")]
    InstructionNotFound,
    /// The organisation locked the name: no lower block of it may be
    /// assigned, and a lock does not go over existing lower ones.
    #[error(
        "the instruction `{name}` is locked at the organisation, or redefined below it: \
         unlock it or remove the lower assignments first"
    )]
    InstructionLocked {
        /// The name.
        name: String,
    },
    /// The node already holds another instruction of that name.
    #[error("this node already has an instruction named `{name}`")]
    InstructionNameTakenAtScope {
        /// The name.
        name: String,
    },
    /// The blocks a node or a task would receive are over the limits.
    #[error("{0}")]
    InstructionsTooLarge(magentos_domain::instructions::TooLarge),
    /// The scope holds no secret of that name.
    #[error("secret does not exist")]
    SecretNotFound,
    /// The scope defines no environment of that name.
    #[error("environment does not exist")]
    EnvironmentNotFound,
    /// A host already registered another identity key.
    #[error("runner host already has a different key")]
    RunnerHostKeyChanged,
    /// A host with no identity key cannot be trusted.
    #[error("runner host has no key to trust")]
    RunnerHostHasNoKey,
    /// The scope has no sync link with that identifier.
    #[error("sync link does not exist")]
    SyncLinkNotFound,
    /// No environment change has that identifier.
    #[error("environment change does not exist")]
    EnvironmentChangeNotFound,
    /// The change was already approved or rejected.
    #[error("environment change was already decided")]
    EnvironmentChangeDecided,
    /// The environment has no such revision.
    #[error("environment revision does not exist")]
    EnvironmentRevisionNotFound,
    /// The scope and environment hold no variable of that name.
    #[error("variable does not exist")]
    VariableNotFound,
    /// A persisted secret violates the secret contract.
    #[error("stored secret is invalid")]
    InvalidSecret,
    /// A persisted attempt row violates the attempt contract.
    #[error("stored attempt is invalid")]
    InvalidAttempt,
    /// A persisted role binding names an unknown role or no single scope.
    #[error("stored role binding is invalid")]
    InvalidRoleBinding,
    /// The custom role does not exist.
    #[error("role does not exist")]
    RoleNotFound,
    /// A binding still gives the custom role.
    #[error("the role is still given; take back its bindings first")]
    RoleInUse,
    /// The role binding does not exist.
    #[error("role binding does not exist")]
    RoleBindingNotFound,
    /// The subject already holds the role there.
    #[error("the subject already holds this role there")]
    RoleBindingExists,
    /// The agent belongs to no one, so its project's roles reach it.
    #[error("no one owns this agent: give a role on its project instead")]
    AgentNotOwned,
    /// The requested change log entry is absent.
    #[error("change log entry does not exist")]
    ChangeLogEntryNotFound,
    /// A persisted change log entry has an unknown kind.
    #[error("invalid change kind: {0}")]
    InvalidChangeKind(String),
    /// A persisted change log entry names an unknown kind of caller.
    #[error("invalid actor kind: {0}")]
    InvalidActorKind(String),
    /// Request input failed contract validation.
    #[error("{0}")]
    InvalidRequest(magentos_contracts::ValidationError),
    /// The agent does not exist.
    #[error("agent does not exist")]
    AgentNotFound,
    /// The agent token does not exist.
    #[error("agent token does not exist")]
    AgentTokenNotFound,
    /// Another agent of the project already uses this name.
    #[error("an agent of this project already uses this name")]
    AgentNameTaken,
    /// The agent is disabled and cannot receive tokens.
    #[error("agent is disabled")]
    AgentDisabled,
    /// The runner host does not exist.
    #[error("runner host not found")]
    RunnerHostNotFound,
    /// The runner host belongs to another owner than the caller's project.
    #[error("this runner host belongs to another owner")]
    RunnerHostOwnedElsewhere,
    /// The caller, or an agent it reports for, does not run on the host.
    #[error("only the host's own agents report for it")]
    NotOnRunnerHost,
    /// A persisted tag violates the tag contract.
    #[error("stored tag is invalid")]
    InvalidTag,
    /// A sibling group already uses the requested name.
    #[error("a sibling group already uses this name")]
    GroupNameTaken,
    /// Another resource of the same kind and owner already uses the name.
    #[error("the name is already taken")]
    NameTaken,
    /// The group would move under itself or one of its descendants.
    #[error("a group cannot move under itself or one of its descendants")]
    GroupCycle,
    /// The move cannot happen until the named obstacles clear.
    #[error("the move is blocked: {0}")]
    MoveBlocked(String),
    /// The move would detach references; retry with force to detach them.
    #[error("the move would detach {0} reference(s); retry with force")]
    MoveDetaches(usize),
    /// Another agent has a current lease for the task.
    #[error("task already has an active lease")]
    TaskAlreadyClaimed,
    /// The task is in a terminal or otherwise non-claimable lifecycle state.
    #[error("task cannot be claimed in its current state")]
    TaskNotClaimable,
    /// The task is assigned to another agent, the only one that may claim it.
    #[error("task is assigned to another agent")]
    TaskAssignedElsewhere,
    /// The task verifies a change, and the agent does not match it: it did not
    /// opt in to the role, lacks what the task requires, or wrote the change.
    #[error("the agent does not match the verification task")]
    VerificationNotMatched,
    /// The agent named for a task is not an enabled agent of its project.
    #[error("the assigned agent must be an enabled agent of the task's project")]
    AgentNotAssignable,
    /// The task is not a discussion, the only kind that takes ticket proposals.
    #[error("task is not a discussion")]
    NotADiscussion,
    /// A discussion changes nothing, so it takes no proposed change.
    #[error("a discussion proposes tickets, not changes")]
    DiscussionTakesNoChange,
    /// The ticket proposal does not exist for that discussion.
    #[error("ticket proposal not found")]
    ProposalNotFound,
    /// The ticket proposal was already accepted, superseded, or dismissed.
    #[error("the ticket proposal is no longer pending")]
    ProposalNotPending,
    /// The caller lacks the capability, or would give more than they hold.
    #[error("{0}")]
    AccessForbidden(String),
    /// The grant or request is already settled, or a limit is reached.
    #[error("{0}")]
    AccessConflict(String),
    /// The grant does not exist or was revoked.
    #[error("grant does not exist")]
    GrantNotFound,
    /// The access request does not exist.
    #[error("access request does not exist")]
    AccessRequestNotFound,
    /// The kit image build does not exist.
    #[error("kit image does not exist")]
    KitImageNotFound,
    /// A stored grant or request is not valid.
    #[error("stored access record is invalid")]
    InvalidStoredAccess,
    /// The task is not in a state that accepts a proposed change.
    #[error("task cannot receive a change in its current state")]
    TaskNotProposable,
    /// The result commit was already proposed for the task.
    #[error("this result was already proposed for the task")]
    ChangeAlreadyProposed,
    /// The task already has a change that has not reached a final state.
    #[error("task already has an open change")]
    TaskHasOpenChange,
    /// A proposed change failed validation against the task it belongs to.
    #[error("{0}")]
    InvalidChange(magentos_contracts::ValidationError),
    /// The caller presented a fencing epoch other than the current one.
    #[error("lease epoch is stale")]
    StaleLeaseEpoch,
    /// The caller does not hold a usable lease on the task.
    #[error("caller does not hold the task lease")]
    LeaseNotHeld,
    /// The caller's lease expired before it could be renewed.
    #[error("task lease has expired")]
    LeaseExpired,
    /// The lease was given back or closed: the agent released the task, or
    /// the discussion ended.
    #[error("the agent has ended this session: it released the task or the discussion closed")]
    LeaseEnded,
    /// The task used every attempt allowed by its retry budget.
    #[error("task retry budget is exhausted")]
    RetryBudgetExhausted,
    /// The tracker ticket is already linked to a task.
    #[error("external ticket is already linked to a task")]
    ExternalTicketAlreadyLinked,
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
    /// A persisted project has a negative lease cap, which the schema forbids.
    #[error("stored project has an invalid lease cap")]
    InvalidProjectLeaseCap,
    /// Deployment did not supply a valid base64-encoded 32-byte secret root key.
    #[error("secret root key must be a base64-encoded 32-byte value")]
    InvalidSecretKey,
    /// Credential encryption or decryption failed.
    #[error("credential encryption failed")]
    SecretEncryption,
    /// Connection credentials require a configured secret cipher.
    #[error("credential encryption is not configured")]
    SecretCipherNotConfigured,
    /// OAuth state was expired, consumed, or unknown.
    #[error("OAuth authorization is invalid or expired")]
    OAuthAuthorizationInvalid,
    /// OAuth provider configuration is missing or malformed.
    #[error("OAuth provider configuration is invalid")]
    OAuthConfigurationInvalid,
    /// A persisted OAuth endpoint URL is invalid.
    #[error("stored OAuth URL is invalid: {0}")]
    InvalidOAuthUrl(url::ParseError),
    /// An encrypted secret did not contain UTF-8 text.
    #[error("encrypted secret has an invalid text encoding")]
    InvalidSecretEncoding,
    /// A persisted connection contains unsupported values.
    #[error("stored connection is invalid")]
    InvalidConnection,
    /// The connection is not owned by the repository's project or its direct owner.
    #[error("connection cannot be used by the repository project")]
    ConnectionNotUsable,
    /// The connection is revoked or needs to be reconnected before use.
    #[error("connection is not active")]
    ConnectionNotActive,
    /// The outbox row is no longer claimed by this delivery: the claim lapsed,
    /// another worker claimed the row since, or it was already settled.
    #[error("outbox delivery is no longer claimed")]
    DeliveryClaimLost,
    /// A command input or response could not be encoded as JSON.
    #[error("command payload could not be serialized")]
    Serialization(#[from] serde_json::Error),
}

#[derive(FromRow)]
struct ProjectRow {
    id: Uuid,
    name: String,
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    max_lease_seconds: i32,
    created_at: DateTime<Utc>,
}

impl TryFrom<ProjectRow> for ProjectResponse {
    type Error = StorageError;

    fn try_from(row: ProjectRow) -> Result<Self, Self::Error> {
        let owner = match (row.organization_id, row.user_id) {
            (Some(id), None) => Some(ProjectOwner::Organization(OrganizationId(id))),
            (None, Some(id)) => Some(ProjectOwner::User(UserId(id))),
            (None, None) => None,
            _ => return Err(StorageError::InvalidProjectOwner),
        };
        Ok(Self {
            id: ProjectId(row.id),
            mrn: magentos_contracts::Mrn::new("project", row.id),
            name: row.name,
            owner,
            max_lease_seconds: u32::try_from(row.max_lease_seconds)
                .map_err(|_| StorageError::InvalidProjectLeaseCap)?,
            created_at: row.created_at,
        })
    }
}

#[derive(FromRow)]
pub(crate) struct OrganizationRow {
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
pub(crate) struct TenantRow {
    id: Uuid,
    slug: String,
    name: String,
    created_at: DateTime<Utc>,
}

impl From<TenantRow> for TenantResponse {
    fn from(row: TenantRow) -> Self {
        Self {
            id: TenantId(row.id),
            mrn: magentos_contracts::Mrn::new("tenant", row.id),
            slug: row.slug,
            name: row.name,
            created_at: row.created_at,
        }
    }
}

#[derive(FromRow)]
pub(crate) struct UserRow {
    id: Uuid,
    name: String,
    email: Option<String>,
    created_at: DateTime<Utc>,
    disabled_at: Option<DateTime<Utc>>,
}

impl From<UserRow> for UserResponse {
    fn from(row: UserRow) -> Self {
        Self {
            id: UserId(row.id),
            mrn: magentos_contracts::Mrn::new("user", row.id),
            name: row.name,
            email: row.email,
            created_at: row.created_at,
            disabled_at: row.disabled_at,
        }
    }
}

pub(crate) const USER_COLUMNS: &str = "id, name, email, created_at, disabled_at";

/// Writes what an account says of its user. Events of one account arrive in
/// order, so the latest one wins.
async fn upsert_user(
    transaction: &mut Transaction<'static, Postgres>,
    account: &AccountResponse,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO users (id, name, email, created_at, disabled_at) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (id) DO UPDATE
            SET name = EXCLUDED.name, email = EXCLUDED.email, disabled_at = EXCLUDED.disabled_at",
    )
    .bind(account.id.0)
    .bind(&account.display_name)
    .bind(&account.email)
    .bind(account.created_at)
    .bind(account.disabled_at)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Payload of `io.magentos.repository.connection_changed.v1`.
#[derive(serde::Serialize)]
struct RepositoryConnectionChanged<'a> {
    previous_connection_id: Option<ConnectionId>,
    #[serde(flatten)]
    repository: &'a RepositoryResponse,
}

/// Columns of a [`RepositoryRow`], in order.
/// A task's description as lists carry it: its first
/// [`magentos_contracts::TASK_LIST_DESCRIPTION_LENGTH`] characters, the last
/// one `…` when cut.
/// A page of tasks stays small even when each task holds a whole issue body.
pub(crate) const TASK_DESCRIPTION_EXCERPT: &str = "CASE WHEN char_length(description) > 280
         THEN left(description, 279) || '…' ELSE description END AS description";

const REPOSITORY_COLUMNS: &str = "id, project_id, name, git_remote_url, default_ref, connection_id, \
     created_at, required_approvals, merge_method, agent_environment";

#[derive(FromRow)]
struct RepositoryRow {
    id: Uuid,
    project_id: Uuid,
    name: String,
    git_remote_url: String,
    default_ref: String,
    connection_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    required_approvals: i32,
    merge_method: String,
    agent_environment: Option<String>,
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
            required_approvals: count(row.required_approvals),
            merge_method: row.merge_method,
            agent_environment: row
                .agent_environment
                .map(magentos_contracts::EnvironmentName::new)
                .transpose()
                .map_err(|_| StorageError::InvalidSecret)?,
        })
    }
}

/// Inserts a ready task and its tracker link, checked beforehand by
/// [`Store::check_new_task`]; returns it with its `created` event.
/// Verifies that a subtask may be added under `parent`: the parent exists,
/// is open, is in the repository, and has fewer than
/// [`magentos_contracts::MAX_SUBTASK_DEPTH`] ancestors.
async fn check_parent(
    pool: &PgPool,
    parent: TaskId,
    repository: RepositoryId,
) -> Result<(), StorageError> {
    let refuse = |message: &str| {
        StorageError::InvalidRequest(magentos_contracts::ValidationError::InvalidSubtask(
            message.to_owned(),
        ))
    };
    let row: Option<(Uuid, String, i64)> = sqlx::query_as(
        "WITH RECURSIVE ancestors AS (
             SELECT id, parent_task_id, 0 AS depth FROM tasks WHERE id = $1
             UNION ALL
             SELECT task.id, task.parent_task_id, ancestors.depth + 1
             FROM tasks task JOIN ancestors ON task.id = ancestors.parent_task_id
         )
         SELECT parent.repository_id, parent.status, (SELECT max(depth) FROM ancestors)::bigint
         FROM tasks parent WHERE parent.id = $1",
    )
    .bind(parent.0)
    .fetch_optional(pool)
    .await?;
    let Some((parent_repository, status, ancestors)) = row else {
        return Err(StorageError::TaskNotFound);
    };
    if parent_repository != repository.0 {
        return Err(refuse("a subtask is in the same repository as its parent"));
    }
    if matches!(status.as_str(), "completed" | "cancelled") {
        return Err(refuse("a finished task takes no more subtasks"));
    }
    if ancestors + 1 > i64::from(magentos_contracts::MAX_SUBTASK_DEPTH) {
        return Err(refuse("the subtasks would go deeper than the limit"));
    }
    Ok(())
}

pub(crate) async fn insert_task(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    request: CreateTaskRequest,
) -> Result<(TaskResponse, NewEvent), StorageError> {
    let task_id = Uuid::new_v4();
    let row = sqlx::query_as::<_, TaskRow>(
        "INSERT INTO tasks
            (id, repository_id, title, base_sha, status, description, priority,
             assigned_agent_id, kind, environment, parent_task_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         RETURNING id, repository_id, title, base_sha, status, version, created_at,
                   attempts, max_attempts, description, priority,
                   assigned_agent_id, kind, parent_task_id",
    )
    .bind(task_id)
    .bind(request.repository_id.0)
    .bind(request.title)
    .bind(request.base_sha)
    .bind(TaskStatus::Ready.as_str())
    .bind(request.description.unwrap_or_default())
    .bind(request.priority.unwrap_or_default())
    .bind(request.assigned_agent_id.map(|agent| agent.0))
    .bind(request.kind.unwrap_or_default().as_str())
    .bind(
        request
            .environment
            .as_ref()
            .map(magentos_contracts::EnvironmentName::as_str),
    )
    .bind(request.parent_task_id.map(|parent| parent.0))
    .fetch_one(&mut **transaction)
    .await?;

    if let Some(link) = request.external_link {
        sqlx::query(
            "INSERT INTO task_external_links
                (task_id, provider, connection_id, external_id, url)
             SELECT $1, provider, id, $3, $4 FROM connections WHERE id = $2",
        )
        .bind(task_id)
        .bind(link.connection_id.0)
        .bind(link.external_id)
        .bind(link.url.map(|url| url.to_string()))
        .execute(&mut **transaction)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(database) if database.is_unique_violation() => {
                StorageError::ExternalTicketAlreadyLinked
            }
            other => StorageError::Database(other),
        })?;
    }

    let response = TaskResponse::from(row);
    let event = NewEvent::new(
        "task",
        response.id.0,
        "io.magentos.task.created.v1",
        &response,
    )?;
    Ok((response, event))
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
    attempts: i32,
    max_attempts: i32,
    description: String,
    priority: i32,
    assigned_agent_id: Option<Uuid>,
    kind: String,
    parent_task_id: Option<Uuid>,
}

/// Filters for [`Store::list_tasks`]; the caller's project scope is separate.
#[derive(Debug, Default)]
pub struct TaskListFilter {
    /// Restrict to the repositories of one project.
    pub project_id: Option<ProjectId>,
    /// Restrict to one repository.
    pub repository_id: Option<RepositoryId>,
    /// Restrict to one lifecycle state.
    pub status: Option<TaskStatus>,
    /// Restrict to tasks carrying a tag.
    pub tag: Option<TagSelector>,
    /// Restrict to one kind; work tasks when absent.
    pub kind: Option<TaskKind>,
    /// Restrict to the subtasks of one task.
    pub parent: Option<TaskId>,
    /// Start after this place in the listing.
    pub after: Option<TaskCursor>,
    /// Maximum number of tasks; defaults to 50 and is capped at 200.
    pub limit: Option<u32>,
}

/// One page of tasks, oldest first.
#[derive(Debug)]
pub struct TaskPage {
    /// The page's tasks.
    pub tasks: Vec<TaskListItem>,
    /// Where the next page starts, if another follows.
    pub next: Option<TaskCursor>,
}

#[derive(FromRow)]
struct TaskListRow {
    #[sqlx(flatten)]
    task: TaskRow,
    lease_holder_id: Option<Uuid>,
    lease_epoch: Option<i64>,
    lease_expires_at: Option<DateTime<Utc>>,
    lease_holder_harness: Option<String>,
    lease_holder_model: Option<String>,
    lease_renewed_at: Option<DateTime<Utc>>,
}

impl From<TaskListRow> for TaskListItem {
    fn from(row: TaskListRow) -> Self {
        Self {
            task: row.task.into(),
            lease: lease_response(
                row.lease_holder_id,
                row.lease_epoch,
                row.lease_expires_at,
                row.lease_holder_harness,
                row.lease_holder_model,
                row.lease_renewed_at,
            ),
        }
    }
}

/// The lease of a `LEFT JOIN leases`, absent when the task never had one.
fn lease_response(
    holder_id: Option<Uuid>,
    epoch: Option<i64>,
    expires_at: Option<DateTime<Utc>>,
    holder_harness: Option<String>,
    holder_model: Option<String>,
    renewed_at: Option<DateTime<Utc>>,
) -> Option<LeaseResponse> {
    match (holder_id, epoch, expires_at) {
        (Some(holder_id), Some(epoch), Some(expires_at)) => Some(LeaseResponse {
            holder_id: AgentId(holder_id),
            epoch,
            expires_at,
            holder_harness,
            holder_model,
            renewed_at,
        }),
        _ => None,
    }
}

impl From<TaskRow> for TaskResponse {
    fn from(row: TaskRow) -> Self {
        Self {
            id: TaskId(row.id),
            mrn: magentos_contracts::Mrn::new("task", row.id),
            repository_id: RepositoryId(row.repository_id),
            title: row.title,
            description: row.description,
            priority: row.priority,
            base_sha: row.base_sha,
            status: row.status,
            version: row.version,
            created_at: row.created_at,
            attempts: count(row.attempts),
            max_attempts: count(row.max_attempts),
            assigned_agent_id: row.assigned_agent_id.map(AgentId),
            kind: TaskKind::parse(&row.kind).unwrap_or_default(),
            parent_task_id: row.parent_task_id.map(TaskId),
        }
    }
}

/// A non-negative counter column as the API shows it.
fn count(value: i32) -> u32 {
    u32::try_from(value).unwrap_or_default()
}

#[derive(FromRow)]
struct TaskDetailRow {
    id: Uuid,
    repository_id: Uuid,
    title: String,
    base_sha: String,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
    attempts: i32,
    max_attempts: i32,
    description: String,
    priority: i32,
    assigned_agent_id: Option<Uuid>,
    kind: String,
    parent_task_id: Option<Uuid>,
    project_id: Uuid,
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    git_remote_url: String,
    default_ref: String,
    repository_connection_id: Option<Uuid>,
    lease_holder_id: Option<Uuid>,
    lease_epoch: Option<i64>,
    lease_expires_at: Option<DateTime<Utc>>,
    lease_holder_harness: Option<String>,
    lease_holder_model: Option<String>,
    lease_renewed_at: Option<DateTime<Utc>>,
    link_provider: Option<String>,
    link_connection_id: Option<Uuid>,
    link_external_id: Option<String>,
    link_url: Option<String>,
}

impl TryFrom<TaskDetailRow> for TaskDetailResponse {
    type Error = StorageError;

    fn try_from(row: TaskDetailRow) -> Result<Self, Self::Error> {
        let owner = match (row.organization_id, row.user_id) {
            (Some(id), None) => Some(ProjectOwner::Organization(OrganizationId(id))),
            (None, Some(id)) => Some(ProjectOwner::User(UserId(id))),
            (None, None) => None,
            _ => return Err(StorageError::InvalidProjectOwner),
        };
        let lease = lease_response(
            row.lease_holder_id,
            row.lease_epoch,
            row.lease_expires_at,
            row.lease_holder_harness,
            row.lease_holder_model,
            row.lease_renewed_at,
        );
        let external_link = match (
            row.link_provider,
            row.link_connection_id,
            row.link_external_id,
        ) {
            (Some(provider), Some(connection_id), Some(external_id)) => {
                Some(TaskExternalLinkResponse {
                    provider,
                    connection_id: ConnectionId(connection_id),
                    external_id,
                    url: row.link_url,
                })
            }
            _ => None,
        };
        Ok(Self {
            task: TaskResponse {
                id: TaskId(row.id),
                mrn: magentos_contracts::Mrn::new("task", row.id),
                repository_id: RepositoryId(row.repository_id),
                title: row.title,
                description: row.description,
                priority: row.priority,
                base_sha: row.base_sha,
                status: row.status,
                version: row.version,
                created_at: row.created_at,
                attempts: count(row.attempts),
                max_attempts: count(row.max_attempts),
                assigned_agent_id: row.assigned_agent_id.map(AgentId),
                kind: TaskKind::parse(&row.kind).unwrap_or_default(),
                parent_task_id: row.parent_task_id.map(TaskId),
            },
            project_id: ProjectId(row.project_id),
            owner,
            repository: TaskRepositoryResponse {
                id: RepositoryId(row.repository_id),
                git_remote_url: row.git_remote_url,
                default_ref: row.default_ref,
                connection_id: row.repository_connection_id.map(ConnectionId),
            },
            lease,
            external_link,
            history: Vec::new(),
            requirements: std::collections::BTreeMap::new(),
            reservation: None,
            verifies: None,
        })
    }
}

#[derive(FromRow)]
struct LeaseRow {
    holder_id: Uuid,
    epoch: i64,
    expires_at: DateTime<Utc>,
    holder_harness: Option<String>,
    holder_model: Option<String>,
}
#[derive(FromRow)]
pub(crate) struct ConnectionRow {
    id: Uuid,
    user_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    provider: String,
    auth_method: String,
    name: String,
    provider_config: Json<serde_json::Value>,
    status: String,
    created_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct EncryptedSecretRow {
    ciphertext: Vec<u8>,
    nonce: Vec<u8>,
    wrapped_key: Vec<u8>,
    wrapping_nonce: Vec<u8>,
}

#[derive(FromRow)]
struct ConnectionCredentialRow {
    provider: String,
    auth_method: String,
    provider_config: Json<serde_json::Value>,
    status: String,
    ciphertext: Option<Vec<u8>>,
    nonce: Option<Vec<u8>>,
    wrapped_key: Option<Vec<u8>>,
    wrapping_nonce: Option<Vec<u8>>,
}

/// Deletes a device authorization and its encrypted device code. Reports
/// whether the row existed.
async fn delete_device_authorization(
    transaction: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<bool, StorageError> {
    let secret_id = sqlx::query_scalar::<_, Uuid>(
        "DELETE FROM oauth_device_authorizations WHERE id = $1 RETURNING device_code_secret_id",
    )
    .bind(id)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(secret_id) = secret_id else {
        return Ok(false);
    };
    sqlx::query("DELETE FROM encrypted_secrets WHERE id = $1")
        .bind(secret_id)
        .execute(&mut **transaction)
        .await?;
    Ok(true)
}

#[derive(FromRow)]
struct OAuthAuthorizationRow {
    user_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    provider: String,
    name: String,
    provider_config: Json<serde_json::Value>,
    code_verifier_secret_id: Uuid,
    client: String,
}

#[derive(FromRow)]
struct OAuthDeviceAuthorizationRow {
    user_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    provider: String,
    name: String,
    provider_config: Json<serde_json::Value>,
    device_code_secret_id: Uuid,
    interval_seconds: i32,
    waiting: bool,
}

#[derive(FromRow)]
struct OAuthProviderConfigurationRow {
    client_id: String,
    client_secret_id: Option<Uuid>,
    authorization_url: String,
    token_url: String,
    scopes: Json<Vec<String>>,
    redirect_uri: String,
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
        let provider =
            ConnectionProvider::new(row.provider).map_err(|_| StorageError::InvalidConnection)?;
        let auth_method = parse_connection_auth_method(&row.auth_method)?;
        Ok(Self {
            id: ConnectionId(row.id),
            mrn: magentos_contracts::Mrn::new("connection", row.id),
            owner,
            provider,
            auth_method,
            name: row.name,
            provider_config: row.provider_config.0,
            status: row.status,
            created_at: row.created_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use chrono::Utc;
    use uuid::Uuid;

    use super::{
        ProjectResponse, ProjectRow, SecretCipher, TaskResponse, TaskRow, granted_lease_seconds,
    };

    #[test]
    fn a_task_is_named_by_its_mrn() {
        let id = Uuid::new_v4();
        let task = TaskResponse::from(TaskRow {
            id,
            repository_id: Uuid::new_v4(),
            title: "Fix the login".to_owned(),
            base_sha: "a".repeat(40),
            status: "ready".to_owned(),
            version: 1,
            created_at: Utc::now(),
            attempts: 0,
            max_attempts: 3,
            description: String::new(),
            priority: 0,
            assigned_agent_id: None,
            kind: "work".to_owned(),
            parent_task_id: None,
        });

        assert_eq!(task.mrn.as_str(), format!("mrn:io.magentos:task:{id}"));
    }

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
    fn legacy_projects_without_owners_remain_readable() {
        let project = ProjectResponse::try_from(ProjectRow {
            id: Uuid::nil(),
            name: "legacy".to_owned(),
            organization_id: None,
            user_id: None,
            max_lease_seconds: 300,
            created_at: Utc::now(),
        })
        .expect("legacy project must be representable");

        assert!(project.owner.is_none());
        assert_eq!(project.max_lease_seconds, 300);
    }

    #[test]
    fn a_lease_is_never_longer_than_the_cap_and_defaults_to_it() {
        assert_eq!(granted_lease_seconds(None, 900), 900);
        assert_eq!(granted_lease_seconds(Some(120), 900), 120);
        assert_eq!(granted_lease_seconds(Some(900), 900), 900);
        assert_eq!(granted_lease_seconds(Some(5000), 900), 900);
        assert_eq!(granted_lease_seconds(Some(u32::MAX), 60), 60);
    }

    #[test]
    fn rejects_root_keys_with_an_invalid_length() {
        assert!(SecretCipher::from_base64(&STANDARD.encode([7_u8; 31]), "v1".to_owned()).is_err());
    }
}
