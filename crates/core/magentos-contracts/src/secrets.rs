//! Scoped secrets: values an organisation, a user, a project, or a repository
//! gives the agents working on its tasks, optionally within an environment.
//!
//! Values live in the deployment's vault and never in these listings: only
//! the agent holding a task's lease reads them, through
//! `GET /v1/tasks/{task_id}/secrets`.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{OrganizationId, ProjectId, RepositoryId, ResourceKind, UserId, ValidationError};

/// Longest secret name, in bytes.
pub const MAX_SECRET_NAME_LENGTH: usize = 128;
/// Largest secret value, in bytes.
pub const MAX_SECRET_VALUE_BYTES: usize = 64 * 1024;

/// Names a secret may not take, because they change how the runner's
/// processes start, or belong to Magentos itself.
const RESERVED_NAMES: [&str; 6] = ["PATH", "HOME", "SHELL", "USER", "PWD", "TMPDIR"];
/// Prefixes a secret name may not start with, for the same reason.
const RESERVED_PREFIXES: [&str; 4] = ["MAGENTOS_", "LD_", "DYLD_", "GIT_"];

/// Longest environment name, in bytes.
pub const MAX_ENVIRONMENT_NAME_LENGTH: usize = 63;

/// Validated environment name: a lower-case label such as `test` or `staging`.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String", into = "String")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, type = "string"))]
pub struct EnvironmentName(String);

impl EnvironmentName {
    /// Validates and builds an environment name.
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();
        validate_environment_name(&value)?;
        Ok(Self(value))
    }

    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for EnvironmentName {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<EnvironmentName> for String {
    fn from(name: EnvironmentName) -> Self {
        name.0
    }
}

impl fmt::Display for EnvironmentName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Verifies that an environment name starts with a lower-case letter and
/// holds only lower-case letters, digits, and `-`.
pub fn validate_environment_name(name: &str) -> Result<(), ValidationError> {
    let shaped = name.len() <= MAX_ENVIRONMENT_NAME_LENGTH
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if shaped {
        Ok(())
    } else {
        Err(ValidationError::InvalidEnvironmentName)
    }
}

/// The query of the routes that name an environment: absent for the scope's
/// base layer.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct EnvironmentQuery {
    /// The environment, or the scope's base layer when absent.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
}

/// Validated secret name: the name of the environment variable it becomes.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "String", into = "String")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, type = "string"))]
pub struct SecretName(String);

impl SecretName {
    /// Validates and builds a secret name.
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();
        validate_secret_name(&value)?;
        Ok(Self(value))
    }

    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SecretName {
    type Error = ValidationError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SecretName> for String {
    fn from(name: SecretName) -> Self {
        name.0
    }
}

impl fmt::Display for SecretName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Verifies that a secret name is an upper-case environment variable name
/// that no process of the runner depends on.
pub fn validate_secret_name(name: &str) -> Result<(), ValidationError> {
    let shaped = !name.is_empty()
        && name.len() <= MAX_SECRET_NAME_LENGTH
        && name
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_uppercase() || byte == b'_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
    if !shaped {
        return Err(ValidationError::InvalidSecretName);
    }
    if RESERVED_NAMES.contains(&name)
        || RESERVED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        return Err(ValidationError::ReservedSecretName(name.to_owned()));
    }
    Ok(())
}

/// The organisation, project owner, project, or repository that owns a secret.
///
/// A task receives the secrets of its repository, its project, and the
/// project's owner, the narrower scope winning on a shared name.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SecretScope {
    /// Shared by the projects of an organisation.
    Organization(OrganizationId),
    /// Shared by the projects a user owns. This is the owner of a project, a
    /// layer between the organisation and the project: not the user scope of
    /// the hierarchy, which is one person's own narrowing layer.
    #[serde(alias = "user")]
    Owner(UserId),
    /// The tasks of one project.
    Project(ProjectId),
    /// The tasks of one repository.
    Repository(RepositoryId),
}

impl SecretScope {
    /// The kind of resource that owns the secret.
    pub fn resource(self) -> ResourceKind {
        match self {
            Self::Organization(_) => ResourceKind::Organization,
            Self::Owner(_) => ResourceKind::User,
            Self::Project(_) => ResourceKind::Project,
            Self::Repository(_) => ResourceKind::Repository,
        }
    }

    /// The owner's identifier.
    pub fn id(self) -> uuid::Uuid {
        match self {
            Self::Organization(id) => id.0,
            Self::Owner(id) => id.0,
            Self::Project(id) => id.0,
            Self::Repository(id) => id.0,
        }
    }
}

/// How far a secret may reach on the runner.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SecretExposure {
    /// Only the checks of `.magentos.toml` see it. The checks run code the
    /// model wrote, so this keeps it out of the model's sight, not out of its
    /// reach: give runners test credentials only.
    #[default]
    Checks,
    /// The harness, and so the model, sees it too.
    Harness,
}

impl SecretExposure {
    /// The name stored and sent for the exposure.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checks => "checks",
            Self::Harness => "harness",
        }
    }

    /// Parses a stored or typed exposure.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "checks" => Some(Self::Checks),
            "harness" => Some(Self::Harness),
            _ => None,
        }
    }
}

/// `PUT /v1/{scope}/{id}/secrets/{name}`: sets a secret's value.
#[derive(Clone, Deserialize, Serialize)]
pub struct SetSecretRequest {
    /// The value. It is written to the vault and never returned.
    pub value: String,
    /// How far it may reach on the runner; `checks` when absent.
    #[serde(default)]
    pub exposure: SecretExposure,
}

impl fmt::Debug for SetSecretRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SetSecretRequest")
            .field("value", &"<redacted>")
            .field("exposure", &self.exposure)
            .finish()
    }
}

/// Verifies a secret's value: non-empty, at most 64 KiB, no NUL byte (an
/// environment variable cannot hold one).
pub fn validate_set_secret(request: &SetSecretRequest) -> Result<(), ValidationError> {
    if request.value.is_empty() {
        return Err(ValidationError::Required("value"));
    }
    if request.value.len() > MAX_SECRET_VALUE_BYTES || request.value.contains('\0') {
        return Err(ValidationError::InvalidSecretValue);
    }
    Ok(())
}

/// A secret as listings show it, without its value.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SecretResponse {
    /// The environment variable it becomes.
    pub name: SecretName,
    /// Who owns it.
    pub scope: SecretScope,
    /// The environment it belongs to; `None` for the scope's base layer.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
    /// How far it may reach on the runner.
    pub exposure: SecretExposure,
    /// The vault's version of its value, one more on every change.
    pub version: i64,
    /// When it was first set.
    pub created_at: DateTime<Utc>,
    /// When its value or exposure last changed.
    pub updated_at: DateTime<Utc>,
}

/// The secrets of one scope, by name.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListSecretsResponse {
    /// The secrets, without their values.
    pub secrets: Vec<SecretResponse>,
}

/// `DELETE /v1/{scope}/{id}/secrets/{name}`: what was removed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeleteSecretResponse {
    /// The removed secret's name.
    pub name: SecretName,
    /// Its owner.
    pub scope: SecretScope,
    /// The environment it belonged to.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
}

/// `GET /v1/tasks/{task_id}/secrets?lease_epoch=`: the query.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct TaskSecretsQuery {
    /// The lease the caller holds on the task.
    pub lease_epoch: i64,
}

/// One secret handed to the agent holding a task's lease.
#[derive(Clone, Deserialize, Serialize)]
pub struct TaskSecret {
    /// The environment variable it becomes.
    pub name: SecretName,
    /// Its value.
    pub value: String,
    /// How far it may reach on the runner.
    pub exposure: SecretExposure,
    /// Where it comes from: the project, or the project's owner.
    pub scope: SecretScope,
}

impl fmt::Debug for TaskSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TaskSecret")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .field("exposure", &self.exposure)
            .field("scope", &self.scope)
            .finish()
    }
}

/// `GET /v1/tasks/{task_id}/secrets`: the secrets of the task's project and
/// of its owner, the project's winning on a shared name.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TaskSecretsResponse {
    /// The secrets, by name.
    pub secrets: Vec<TaskSecret>,
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn secret_names_are_upper_case_environment_variables() {
        for name in [
            "A",
            "_A",
            "TEST_DATABASE_URL",
            "STRIPE_KEY_2",
            &"A".repeat(128),
        ] {
            assert!(SecretName::new(name).is_ok(), "{name}");
        }
        let too_long = "A".repeat(129);
        for name in ["", "a", "1A", "A-B", "A B", "A.B", "É", &too_long] {
            assert_eq!(
                SecretName::new(name),
                Err(ValidationError::InvalidSecretName),
                "{name}"
            );
        }
    }

    #[test]
    fn environment_names_are_lower_case_labels() {
        for name in ["test", "staging", "a", "e2e-1", &"a".repeat(63)] {
            assert!(EnvironmentName::new(name).is_ok(), "{name}");
        }
        let too_long = "a".repeat(64);
        for name in ["", "Test", "1st", "-a", "a_b", "a b", "é", &too_long] {
            assert_eq!(
                EnvironmentName::new(name),
                Err(ValidationError::InvalidEnvironmentName),
                "{name}"
            );
        }
        assert!(serde_json::from_str::<EnvironmentName>("\"Bad\"").is_err());
    }

    #[test]
    fn the_repository_is_a_secret_scope() {
        let id = Uuid::new_v4();
        let scope = SecretScope::Repository(RepositoryId(id));
        assert_eq!(
            (scope.resource(), scope.id()),
            (ResourceKind::Repository, id)
        );
        let json = serde_json::to_string(&scope).unwrap();
        assert_eq!(serde_json::from_str::<SecretScope>(&json).unwrap(), scope);
    }

    #[test]
    fn names_the_runner_depends_on_are_reserved() {
        for name in [
            "PATH",
            "HOME",
            "MAGENTOS_TOKEN",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "GIT_SSH_COMMAND",
        ] {
            assert_eq!(
                SecretName::new(name),
                Err(ValidationError::ReservedSecretName(name.to_owned())),
                "{name}"
            );
        }
        assert!(SecretName::new("PATHS").is_ok());
    }

    #[test]
    fn a_name_is_validated_when_deserialized() {
        assert!(serde_json::from_str::<SecretName>("\"OK\"").is_ok());
        assert!(serde_json::from_str::<SecretName>("\"bad\"").is_err());
    }

    #[test]
    fn values_are_non_empty_bounded_and_free_of_nul() {
        let request = |value: &str| SetSecretRequest {
            value: value.to_owned(),
            exposure: SecretExposure::Checks,
        };
        assert!(validate_set_secret(&request("postgres://x\nline two")).is_ok());
        assert!(validate_set_secret(&request(&"a".repeat(MAX_SECRET_VALUE_BYTES))).is_ok());
        assert_eq!(
            validate_set_secret(&request("")),
            Err(ValidationError::Required("value"))
        );
        assert_eq!(
            validate_set_secret(&request(&"a".repeat(MAX_SECRET_VALUE_BYTES + 1))),
            Err(ValidationError::InvalidSecretValue)
        );
        assert_eq!(
            validate_set_secret(&request("a\0b")),
            Err(ValidationError::InvalidSecretValue)
        );
    }

    #[test]
    fn the_exposure_defaults_to_the_checks() {
        let request: SetSecretRequest = serde_json::from_str(r#"{"value":"v"}"#).unwrap();
        assert_eq!(request.exposure, SecretExposure::Checks);
        for exposure in [SecretExposure::Checks, SecretExposure::Harness] {
            assert_eq!(SecretExposure::parse(exposure.as_str()), Some(exposure));
        }
    }

    #[test]
    fn debug_output_never_shows_a_value() {
        let request = SetSecretRequest {
            value: "hunter2-value".to_owned(),
            exposure: SecretExposure::Harness,
        };
        let secret = TaskSecret {
            name: SecretName::new("A").unwrap(),
            value: "hunter2-value".to_owned(),
            exposure: SecretExposure::Checks,
            scope: SecretScope::Project(ProjectId(Uuid::nil())),
        };
        assert!(!format!("{request:?}").contains("hunter2"));
        assert!(!format!("{secret:?}").contains("hunter2"));
    }

    #[test]
    fn a_scope_serializes_with_its_kind_and_id() {
        let scope = SecretScope::Organization(OrganizationId(Uuid::nil()));
        assert_eq!(
            serde_json::to_value(scope).unwrap(),
            serde_json::json!({"kind": "organization", "id": Uuid::nil()})
        );
        assert_eq!(scope.resource(), ResourceKind::Organization);
    }
}
