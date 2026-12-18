//! Environments and variables: named sets of values (`test`, `staging`) that
//! an organisation, a user, a project, or a repository defines, and the
//! agents working on its tasks may receive (ADR 0017).
//!
//! A variable is a secret that is not secret: its value is stored and listed
//! like any setting. Secrets of an environment are in [`crate::secrets`].

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    EnvironmentName, SecretExposure, SecretName, SecretScope, TaskSecret, ValidationError,
    secrets::MAX_SECRET_VALUE_BYTES,
};

/// Longest environment description, in characters.
pub const MAX_ENVIRONMENT_DESCRIPTION_LENGTH: usize = 500;

/// What agents may do with an environment's variables.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum VariableAccess {
    /// Agents neither receive nor propose variables.
    #[default]
    None,
    /// Agents receive them.
    Read,
    /// Agents receive them and may propose changes.
    ReadWrite,
}

/// What agents may do with an environment's secrets.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SecretAccess {
    /// Agents neither receive nor propose secrets.
    #[default]
    None,
    /// Agents receive them.
    Read,
    /// Agents may propose a value but never receive one.
    Write,
    /// Both.
    ReadWrite,
}

impl VariableAccess {
    /// The name stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Read => "read",
            Self::ReadWrite => "read_write",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "read" => Some(Self::Read),
            "read_write" => Some(Self::ReadWrite),
            _ => None,
        }
    }

    /// Whether the parcel carries the variables.
    pub fn delivers(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Whether an agent may propose a change.
    pub fn may_propose(self) -> bool {
        matches!(self, Self::ReadWrite)
    }
}

impl SecretAccess {
    /// The name stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read_write",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "read" => Some(Self::Read),
            "write" => Some(Self::Write),
            "read_write" => Some(Self::ReadWrite),
            _ => None,
        }
    }

    /// Whether the parcel carries the secrets.
    pub fn delivers(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    /// Whether an agent may propose a change.
    pub fn may_propose(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

/// An environment as one scope defines it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EnvironmentResponse {
    /// Its name.
    pub name: EnvironmentName,
    /// The scope that defines it.
    pub scope: SecretScope,
    /// What it is for.
    pub description: String,
    /// What agents may do with its variables.
    pub agent_variables: VariableAccess,
    /// What agents may do with its secrets.
    pub agent_secrets: SecretAccess,
    /// Whether secrets go only to runner hosts an operator trusts.
    pub require_trusted_host: bool,
    /// Raised by every change to its contents or settings.
    pub revision: i64,
    /// When it was first created.
    pub created_at: DateTime<Utc>,
    /// When it last changed.
    pub updated_at: DateTime<Utc>,
}

/// The environments one scope defines, by name.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListEnvironmentsResponse {
    /// The environments.
    pub environments: Vec<EnvironmentResponse>,
}

/// `PUT /v1/{scope}/{id}/environments/{name}`: creates an environment or
/// changes its settings. What is absent stays as it is, or takes the default
/// for a new environment: no access for agents.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PutEnvironmentRequest {
    /// What it is for.
    #[serde(default)]
    pub description: Option<String>,
    /// What agents may do with its variables.
    #[serde(default)]
    pub agent_variables: Option<VariableAccess>,
    /// What agents may do with its secrets.
    #[serde(default)]
    pub agent_secrets: Option<SecretAccess>,
    /// Whether secrets go only to runner hosts an operator trusts.
    #[serde(default)]
    pub require_trusted_host: Option<bool>,
}

/// Verifies an environment's settings.
pub fn validate_put_environment(request: &PutEnvironmentRequest) -> Result<(), ValidationError> {
    if request.description.as_ref().is_some_and(|description| {
        description.chars().count() > MAX_ENVIRONMENT_DESCRIPTION_LENGTH
            || description.chars().any(char::is_control)
    }) {
        return Err(ValidationError::InvalidEnvironmentDescription);
    }
    Ok(())
}

/// `DELETE /v1/{scope}/{id}/environments/{name}`: what was removed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeleteEnvironmentResponse {
    /// The removed environment.
    pub name: EnvironmentName,
    /// The scope that defined it.
    pub scope: SecretScope,
}

/// `PUT /v1/{scope}/{id}/variables/{name}`: sets a variable.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SetVariableRequest {
    /// The value.
    pub value: String,
    /// Whether the checks only, or the harness too, receive it; the harness
    /// when absent, since a variable is not secret.
    #[serde(default = "harness")]
    pub exposure: SecretExposure,
}

fn harness() -> SecretExposure {
    SecretExposure::Harness
}

/// Verifies a variable's value: at most 64 KiB, no NUL byte. Unlike a
/// secret's it may be empty.
pub fn validate_set_variable(request: &SetVariableRequest) -> Result<(), ValidationError> {
    if request.value.len() > MAX_SECRET_VALUE_BYTES || request.value.contains('\0') {
        return Err(ValidationError::InvalidSecretValue);
    }
    Ok(())
}

/// A variable as listings show it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VariableResponse {
    /// The environment variable it becomes.
    pub name: SecretName,
    /// Who defines it.
    pub scope: SecretScope,
    /// The environment it belongs to; `None` for the scope's base layer.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
    /// Its value.
    pub value: String,
    /// Who receives it on the runner.
    pub exposure: SecretExposure,
    /// One more on every change.
    pub version: i64,
    /// When it was first set.
    pub created_at: DateTime<Utc>,
    /// When it last changed.
    pub updated_at: DateTime<Utc>,
}

/// The variables of one scope, base layer first, then by environment and name.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListVariablesResponse {
    /// The variables.
    pub variables: Vec<VariableResponse>,
}

/// `DELETE /v1/{scope}/{id}/variables/{name}`: what was removed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeleteVariableResponse {
    /// The removed variable's name.
    pub name: SecretName,
    /// The scope that defined it.
    pub scope: SecretScope,
    /// The environment it belonged to.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
}

/// One variable handed to the agent holding a task's lease.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct TaskVariable {
    /// The environment variable it becomes.
    pub name: SecretName,
    /// Its value.
    pub value: String,
    /// Who receives it on the runner.
    pub exposure: SecretExposure,
    /// Where it comes from.
    pub scope: SecretScope,
    /// The environment it comes from; `None` for a base layer.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
}

/// One revision of an environment in a listing.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EnvironmentRevisionSummary {
    /// The revision number.
    pub revision: i64,
    /// How many variables it held.
    pub variables: u32,
    /// How many secrets it listed.
    pub secrets: u32,
    /// When it was made.
    pub created_at: DateTime<Utc>,
}

/// The revisions of one environment, newest first.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListEnvironmentRevisionsResponse {
    /// The revisions.
    pub revisions: Vec<EnvironmentRevisionSummary>,
}

/// What an environment's settings were at a revision.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SnapshotSettings {
    /// What it is for.
    pub description: String,
    /// What agents may do with its variables.
    pub agent_variables: VariableAccess,
    /// What agents may do with its secrets.
    pub agent_secrets: SecretAccess,
    /// Whether secrets go only to trusted runner hosts.
    pub require_trusted_host: bool,
}

/// A variable at a revision.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SnapshotVariable {
    /// Its name.
    pub name: SecretName,
    /// Its value.
    pub value: String,
    /// Who receives it on the runner.
    pub exposure: SecretExposure,
}

/// A secret at a revision: never its value, which stays in the vault.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SnapshotSecret {
    /// Its name.
    pub name: SecretName,
    /// Who receives it on the runner.
    pub exposure: SecretExposure,
    /// Its version in the vault.
    pub version: i64,
}

/// Everything an environment held at a revision.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EnvironmentSnapshot {
    /// Its settings.
    pub settings: SnapshotSettings,
    /// Its variables, by name.
    pub variables: Vec<SnapshotVariable>,
    /// Its secrets, by name.
    pub secrets: Vec<SnapshotSecret>,
}

/// `GET /v1/{scope}/{id}/environments/{name}/history/{revision}`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EnvironmentRevisionResponse {
    /// The revision number.
    pub revision: i64,
    /// When it was made.
    pub created_at: DateTime<Utc>,
    /// What the environment held.
    pub snapshot: EnvironmentSnapshot,
}

/// `POST /v1/{scope}/{id}/environments/{name}/rollback`: restores the
/// settings and variables of a revision as a new revision. Secrets are not
/// restored: their values live in the vault, which the history never held.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RollbackEnvironmentRequest {
    /// The revision to return to.
    pub revision: i64,
}

/// What an agent proposes to change in its task's environment.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum EnvironmentChangeKind {
    /// Set a variable to a value.
    SetVariable,
    /// Delete a variable.
    DeleteVariable,
    /// Ask a person to add a secret; the agent never supplies its value.
    RequestSecret,
}

impl EnvironmentChangeKind {
    /// The name stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SetVariable => "set_variable",
            Self::DeleteVariable => "delete_variable",
            Self::RequestSecret => "request_secret",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "set_variable" => Some(Self::SetVariable),
            "delete_variable" => Some(Self::DeleteVariable),
            "request_secret" => Some(Self::RequestSecret),
            _ => None,
        }
    }
}

/// Where a proposed change stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum EnvironmentChangeStatus {
    /// Waiting for a person.
    Pending,
    /// Applied (a requested secret: acknowledged, to be set by a person).
    Approved,
    /// Declined.
    Rejected,
}

impl EnvironmentChangeStatus {
    /// The name stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// `POST /v1/tasks/{task_id}/environment/changes`: an agent holding the
/// task's lease proposes one edit to the task's environment.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProposeEnvironmentChangeRequest {
    /// The epoch of the lease the agent holds.
    pub lease_epoch: i64,
    /// What to do.
    pub kind: EnvironmentChangeKind,
    /// The variable or secret.
    pub name: SecretName,
    /// A variable's new value; required for `set_variable`, refused otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Who receives it on the runner; `harness` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<SecretExposure>,
    /// Why, for the person who decides; at most 500 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Verifies a proposal: a value exactly for `set_variable`, within the size
/// limit and free of NUL; a note short and on one line.
pub fn validate_propose_environment_change(
    request: &ProposeEnvironmentChangeRequest,
) -> Result<(), ValidationError> {
    match (request.kind, request.value.as_deref()) {
        (EnvironmentChangeKind::SetVariable, Some(value))
            if value.len() <= MAX_SECRET_VALUE_BYTES && !value.contains('\0') => {}
        (EnvironmentChangeKind::SetVariable, _) => return Err(ValidationError::InvalidSecretValue),
        (_, None) => {}
        (_, Some(_)) => return Err(ValidationError::InvalidSecretValue),
    }
    if request.note.as_ref().is_some_and(|note| {
        note.chars().count() > MAX_ENVIRONMENT_DESCRIPTION_LENGTH
            || note.chars().any(char::is_control)
    }) {
        return Err(ValidationError::InvalidEnvironmentDescription);
    }
    Ok(())
}

/// A proposed change.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EnvironmentChangeResponse {
    /// Its identifier.
    pub id: crate::EnvironmentChangeId,
    /// The environment it targets.
    pub environment: EnvironmentName,
    /// The scope that defines the environment.
    pub scope: SecretScope,
    /// The task whose agent proposed it.
    pub task_id: crate::TaskId,
    /// The agent that proposed it.
    pub agent_id: crate::AgentId,
    /// What it does.
    pub kind: EnvironmentChangeKind,
    /// The variable or secret.
    pub name: SecretName,
    /// A variable's proposed value.
    #[serde(default)]
    pub value: Option<String>,
    /// Who receives it on the runner.
    pub exposure: SecretExposure,
    /// Why.
    pub note: String,
    /// Where it stands.
    pub status: EnvironmentChangeStatus,
    /// When it was proposed.
    pub created_at: DateTime<Utc>,
    /// When a person decided it.
    #[serde(default)]
    pub decided_at: Option<DateTime<Utc>>,
}

/// The changes proposed for one scope's environments, newest first.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListEnvironmentChangesResponse {
    /// The changes.
    pub changes: Vec<EnvironmentChangeResponse>,
}

/// `GET /v1/tasks/{task_id}/environment?lease_epoch=`: what the agent holding
/// the task's lease receives from the task's scopes and environment.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct TaskEnvironmentResponse {
    /// The environment the task runs with, if it has one and it exists.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
    /// Its variables, by name.
    pub variables: Vec<TaskVariable>,
    /// Its secrets, by name, with their values.
    pub secrets: Vec<TaskSecret>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_names_round_trip() {
        for access in [
            SecretAccess::None,
            SecretAccess::Read,
            SecretAccess::Write,
            SecretAccess::ReadWrite,
        ] {
            assert_eq!(SecretAccess::parse(access.as_str()), Some(access));
            assert_eq!(
                serde_json::to_string(&access).unwrap(),
                format!("\"{}\"", access.as_str())
            );
        }
        for access in [
            VariableAccess::None,
            VariableAccess::Read,
            VariableAccess::ReadWrite,
        ] {
            assert_eq!(VariableAccess::parse(access.as_str()), Some(access));
        }
        assert_eq!(VariableAccess::parse("write"), None);
    }

    #[test]
    fn write_only_secrets_are_proposed_never_delivered() {
        assert!(!SecretAccess::Write.delivers());
        assert!(SecretAccess::Write.may_propose());
        assert!(SecretAccess::Read.delivers() && !SecretAccess::Read.may_propose());
        assert!(!SecretAccess::None.delivers() && !SecretAccess::None.may_propose());
        assert!(VariableAccess::Read.delivers() && !VariableAccess::Read.may_propose());
        assert!(VariableAccess::ReadWrite.may_propose());
        assert!(!VariableAccess::None.delivers());
    }

    #[test]
    fn a_proposal_carries_a_value_only_to_set_a_variable() {
        let request = |kind, value: Option<&str>| ProposeEnvironmentChangeRequest {
            lease_epoch: 1,
            kind,
            name: SecretName::new("RUST_LOG").unwrap(),
            value: value.map(str::to_owned),
            exposure: None,
            note: None,
        };
        use EnvironmentChangeKind::{DeleteVariable, RequestSecret, SetVariable};
        assert!(validate_propose_environment_change(&request(SetVariable, Some("x"))).is_ok());
        assert!(validate_propose_environment_change(&request(SetVariable, None)).is_err());
        assert!(validate_propose_environment_change(&request(DeleteVariable, None)).is_ok());
        assert!(validate_propose_environment_change(&request(DeleteVariable, Some("x"))).is_err());
        assert!(validate_propose_environment_change(&request(RequestSecret, Some("x"))).is_err());
    }

    #[test]
    fn a_variable_may_be_empty_but_not_huge_or_hold_nul() {
        let request = |value: &str| SetVariableRequest {
            value: value.to_owned(),
            exposure: SecretExposure::Harness,
        };
        assert!(validate_set_variable(&request("")).is_ok());
        assert!(validate_set_variable(&request(&"a".repeat(MAX_SECRET_VALUE_BYTES))).is_ok());
        assert!(validate_set_variable(&request(&"a".repeat(MAX_SECRET_VALUE_BYTES + 1))).is_err());
        assert!(validate_set_variable(&request("a\0b")).is_err());
    }

    #[test]
    fn a_variable_is_exposed_to_the_harness_unless_said_otherwise() {
        let request: SetVariableRequest = serde_json::from_str(r#"{"value":"x"}"#).unwrap();
        assert_eq!(request.exposure, SecretExposure::Harness);
    }

    #[test]
    fn descriptions_are_short_single_line_text() {
        let described = |text: &str| PutEnvironmentRequest {
            description: Some(text.to_owned()),
            ..PutEnvironmentRequest::default()
        };
        assert!(validate_put_environment(&described("Integration database")).is_ok());
        assert!(validate_put_environment(&described(&"a".repeat(501))).is_err());
        assert!(validate_put_environment(&described("two\nlines")).is_err());
        assert!(validate_put_environment(&PutEnvironmentRequest::default()).is_ok());
    }
}
