//! Versioned request, response, identifier, and validation contracts shared by
//! Magentos transports and application services.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident) => {
        #[doc = concat!("Opaque identifier for a ", stringify!($name), " resource.")]
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);
    };
}

id_type!(ProjectId);
id_type!(RepositoryId);
id_type!(TaskId);
id_type!(AgentId);
id_type!(OrganizationId);
id_type!(UserId);
id_type!(ConnectionId);

/// Stable public Magentos resource name.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Mrn(String);

impl Mrn {
    /// Builds the canonical MRN for a resource with a UUID identity.
    pub fn new(resource: &'static str, id: Uuid) -> Self {
        Self(format!("mrn:magentos:{resource}:{id}"))
    }

    /// Returns the canonical string representation.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Request for creating an organization.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateOrganizationRequest {
    /// Human-readable organization name.
    pub name: String,
}

/// Persisted organization returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct OrganizationResponse {
    /// Internal stable identifier.
    pub id: OrganizationId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Human-readable organization name.
    pub name: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Request for creating a Magentos user.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateUserRequest {
    /// Human-readable user name.
    pub name: String,
}

/// Persisted user returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct UserResponse {
    /// Internal stable identifier.
    pub id: UserId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Human-readable user name.
    pub name: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Exactly one principal that owns a project.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "owner_type", content = "owner_id", rename_all = "snake_case")]
pub enum ProjectOwner {
    /// An organization owns the project.
    Organization(OrganizationId),
    /// A user owns the project.
    User(UserId),
}

/// Stable provider kind resolved through the connection provider registry.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ConnectionProvider(String);

impl ConnectionProvider {
    /// Validates and builds a provider kind.
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();
        let valid = !value.is_empty()
            && value.len() <= 63
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !valid {
            return Err(ValidationError::InvalidConnectionProvider);
        }
        Ok(Self(value))
    }

    /// Returns the registry lookup key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Credential type used by a provider connection.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionAuthMethod {
    /// Provider OAuth access and refresh tokens.
    OAuth,
    /// A provider personal access token.
    PersonalAccessToken,
    /// Public generic Git access without a secret.
    Public,
    /// A generic Git HTTPS credential.
    HttpsToken,
    /// A generic Git SSH private key.
    SshKey,
}

/// Principal that owns a reusable provider connection.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "owner_type", content = "owner_id", rename_all = "snake_case")]
pub enum ConnectionOwner {
    /// A user owns the connection.
    User(UserId),
    /// An organization owns the connection.
    Organization(OrganizationId),
    /// A project owns the connection.
    Project(ProjectId),
}

/// Request for registering a connection and its encrypted credential material.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateConnectionRequest {
    /// Principal that owns the connection.
    pub owner: ConnectionOwner,
    /// Provider used by the connection.
    pub provider: ConnectionProvider,
    /// Credential method used by the provider.
    pub auth_method: ConnectionAuthMethod,
    /// Human-readable connection name, unique within its owner.
    pub name: String,
    /// Provider-specific non-secret settings validated by the provider adapter.
    #[serde(default)]
    pub provider_config: serde_json::Value,
    /// Secret credential material. Public connections omit this field.
    pub credential: Option<String>,
}

/// Persisted connection returned by the API without credential material.
#[derive(Debug, Deserialize, Serialize)]
pub struct ConnectionResponse {
    /// Internal stable identifier.
    pub id: ConnectionId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Principal that owns the connection.
    pub owner: ConnectionOwner,
    /// Provider used by the connection.
    pub provider: ConnectionProvider,
    /// Credential method used by the provider.
    pub auth_method: ConnectionAuthMethod,
    /// Provider-specific non-secret settings.
    pub provider_config: serde_json::Value,
    /// Human-readable connection name.
    pub name: String,
    /// Lifecycle status.
    pub status: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Request to begin a browser-based OAuth connection.
#[derive(Debug, Deserialize, Serialize)]
pub struct StartOAuthConnectionRequest {
    /// Principal that will own the resulting connection.
    pub owner: ConnectionOwner,
    /// Registered provider that handles the OAuth flow.
    pub provider: ConnectionProvider,
    /// Human-readable connection name.
    pub name: String,
    /// Provider-specific, non-secret connection settings.
    #[serde(default)]
    pub provider_config: serde_json::Value,
}

/// Authorization URL generated by the API for a pending OAuth connection.
#[derive(Debug, Deserialize, Serialize)]
pub struct StartOAuthConnectionResponse {
    /// URL that the caller must open in the user's browser.
    pub authorization_url: Url,
}

/// Callback values captured by the local OAuth listener.
#[derive(Debug, Deserialize, Serialize)]
pub struct CompleteOAuthConnectionRequest {
    /// Single-use authorization state returned by the provider.
    pub state: String,
    /// Authorization code returned by the provider.
    pub code: String,
}

/// Validates whether a credential is present for the selected method.
pub fn validate_connection_credential(
    auth_method: ConnectionAuthMethod,
    credential: Option<&str>,
) -> Result<(), ValidationError> {
    match (auth_method, credential) {
        (ConnectionAuthMethod::Public, None) => Ok(()),
        (ConnectionAuthMethod::Public, Some(_)) => Err(ValidationError::UnexpectedCredential),
        (_, Some(value)) if !value.trim().is_empty() => Ok(()),
        _ => Err(ValidationError::Required("credential")),
    }
}

/// Request for creating a project that owns repositories and policies.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateProjectRequest {
    /// Human-readable project name.
    pub name: String,
    /// Principal that exclusively owns the project.
    pub owner: ProjectOwner,
}

/// Persisted project returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct ProjectResponse {
    /// Stable project identifier.
    pub id: ProjectId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Human-readable project name.
    pub name: String,
    /// Principal that exclusively owns the project.
    pub owner: ProjectOwner,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Request for registering a Git repository in a project.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateRepositoryRequest {
    /// Project that owns the repository.
    pub project_id: ProjectId,
    /// Repository display name, unique within its project.
    pub name: String,
    /// Clone or fetch URL for the Git remote.
    pub git_remote_url: Url,
    /// Protected ref used as the default integration target.
    pub default_ref: Option<String>,
    /// Optional permitted connection used for authenticated Git access.
    pub connection_id: Option<ConnectionId>,
}

/// Persisted repository returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct RepositoryResponse {
    /// Stable repository identifier.
    pub id: RepositoryId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Project that owns the repository.
    pub project_id: ProjectId,
    /// Repository display name.
    pub name: String,
    /// Configured Git remote URL.
    pub git_remote_url: Url,
    /// Default target ref for future integrations.
    pub default_ref: String,
    /// Optional connection used for authenticated Git access.
    pub connection_id: Option<ConnectionId>,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Request for creating a task from a fixed Git object.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateTaskRequest {
    /// Repository containing the task's source baseline.
    pub repository_id: RepositoryId,
    /// Concise work description.
    pub title: String,
    /// SHA-1 or SHA-256 Git object ID used as the immutable baseline.
    pub base_sha: String,
}

/// Persisted task returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct TaskResponse {
    /// Stable task identifier.
    pub id: TaskId,
    /// Repository containing the task's baseline.
    pub repository_id: RepositoryId,
    /// Concise work description.
    pub title: String,
    /// Immutable Git baseline for the task.
    pub base_sha: String,
    /// Current task lifecycle state.
    pub status: String,
    /// Optimistic-concurrency version.
    pub version: i64,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Request for acquiring a time-limited task lease.
#[derive(Debug, Deserialize, Serialize)]
pub struct ClaimTaskRequest {
    /// Agent requesting exclusive work authority.
    pub agent_id: AgentId,
    /// Requested lease duration, capped by server policy.
    pub requested_lease_seconds: u32,
}

/// Lease result returned after a successful or idempotently replayed claim.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ClaimTaskResponse {
    /// Claimed task.
    pub task_id: TaskId,
    /// Resulting task lifecycle state.
    pub status: String,
    /// Monotonic fencing token required by future protected operations.
    pub lease_epoch: i64,
    /// Database-authoritative expiry time.
    pub expires_at: DateTime<Utc>,
}

/// Verifies that an input contains non-whitespace content.
pub fn validate_required(field: &'static str, value: &str) -> Result<(), ValidationError> {
    if value.trim().is_empty() {
        return Err(ValidationError::Required(field));
    }

    Ok(())
}

/// Verifies a full SHA-1 or SHA-256 Git object ID.
pub fn validate_git_sha(value: &str) -> Result<(), ValidationError> {
    let is_valid_length = matches!(value.len(), 40 | 64);
    if !is_valid_length || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ValidationError::InvalidGitSha);
    }

    Ok(())
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ValidationError {
    /// A required field was empty or only whitespace.
    #[error("{0} is required")]
    Required(&'static str),
    /// A source baseline was not a supported Git object ID.
    #[error("base_sha must be a 40- or 64-character hexadecimal Git object ID")]
    InvalidGitSha,
    /// A provider kind was empty or not lower snake case.
    #[error("provider must be a lower snake case identifier")]
    InvalidConnectionProvider,
    /// A public connection cannot include secret material.
    #[error("public connections cannot include credential material")]
    UnexpectedCredential,
}

#[cfg(test)]
mod tests {
    use super::{
        ConnectionAuthMethod, ConnectionProvider, validate_connection_credential, validate_git_sha,
    };

    #[test]
    fn accepts_sha1_and_sha256_git_object_ids() {
        assert!(validate_git_sha(&"a".repeat(40)).is_ok());
        assert!(validate_git_sha(&"b".repeat(64)).is_ok());
    }

    #[test]
    fn rejects_invalid_git_object_ids() {
        assert!(validate_git_sha("not-a-sha").is_err());
        assert!(validate_git_sha(&"g".repeat(40)).is_err());
    }

    #[test]
    fn validates_connection_credential_presence() {
        assert!(
            validate_connection_credential(
                ConnectionAuthMethod::PersonalAccessToken,
                Some("token")
            )
            .is_ok()
        );
        assert!(
            validate_connection_credential(ConnectionAuthMethod::SshKey, Some("private-key"))
                .is_ok()
        );
        assert!(
            validate_connection_credential(ConnectionAuthMethod::Public, Some("secret")).is_err()
        );
        assert!(validate_connection_credential(ConnectionAuthMethod::OAuth, None).is_err());
    }

    #[test]
    fn accepts_extensible_provider_kinds() {
        assert!(ConnectionProvider::new("github").is_ok());
        assert!(ConnectionProvider::new("self_hosted_git").is_ok());
        assert!(ConnectionProvider::new("GitHub").is_err());
    }
}
