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

/// Request for creating a project that owns repositories and policies.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateProjectRequest {
    /// Human-readable project name.
    pub name: String,
}

/// Persisted project returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct ProjectResponse {
    /// Stable project identifier.
    pub id: ProjectId,
    /// Human-readable project name.
    pub name: String,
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
}

/// Persisted repository returned by the API.
#[derive(Debug, Deserialize, Serialize)]
pub struct RepositoryResponse {
    /// Stable repository identifier.
    pub id: RepositoryId,
    /// Project that owns the repository.
    pub project_id: ProjectId,
    /// Repository display name.
    pub name: String,
    /// Configured Git remote URL.
    pub git_remote_url: Url,
    /// Default target ref for future integrations.
    pub default_ref: String,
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
}

#[cfg(test)]
mod tests {
    use super::validate_git_sha;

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
}
