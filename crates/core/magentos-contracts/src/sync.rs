//! Sync links: an environment mirrored to or from an external platform, with
//! one source (ADR 0017). On a `push` Magentos is the source; on a `pull` the
//! platform is. A platform never discloses a secret's value, so a pull
//! brings variables in and only names the secrets it holds.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{ConnectionId, EnvironmentName, SecretScope, ValidationError};

/// Longest repository or remote environment name.
pub const MAX_SYNC_TARGET_LENGTH: usize = 200;

/// Which side is the source.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SyncDirection {
    /// Magentos is the source; the platform is changed.
    Push,
    /// The platform is the source; Magentos is changed.
    Pull,
}

impl SyncDirection {
    /// The name stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Pull => "pull",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "push" => Some(Self::Push),
            "pull" => Some(Self::Pull),
            _ => None,
        }
    }
}

/// How the last run of a link ended.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SyncStatus {
    /// Every step was applied.
    Ok,
    /// Something failed; `last_error` says what.
    Failed,
}

impl SyncStatus {
    /// The name stored and sent.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ok" => Some(Self::Ok),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// `POST /v1/{scope}/{id}/sync-links`: mirrors one environment of the scope,
/// or its base layer, with a repository of a connected platform.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateSyncLinkRequest {
    /// The environment of the scope to mirror; its base layer when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentName>,
    /// The connection that reaches the platform.
    pub connection_id: ConnectionId,
    /// The repository on the platform, `owner/name`.
    pub repository: String,
    /// The platform's environment of that repository; the repository's own
    /// variables and secrets when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_environment: Option<String>,
    /// Which side is the source.
    pub direction: SyncDirection,
    /// Whether the destination loses what the source does not have. Off by
    /// default: nothing is deleted unless asked.
    #[serde(default)]
    pub prune: bool,
}

/// Verifies a link: a repository as `owner/name`, a plain remote environment.
pub fn validate_create_sync_link(request: &CreateSyncLinkRequest) -> Result<(), ValidationError> {
    let plain = |text: &str| {
        !text.is_empty()
            && text.chars().count() <= MAX_SYNC_TARGET_LENGTH
            && !text.chars().any(|c| c.is_control() || c == '?' || c == '#')
    };
    let repository_ok = request
        .repository
        .split_once('/')
        .is_some_and(|(owner, name)| {
            let part = |text: &str| {
                !text.is_empty()
                    && text != "."
                    && text != ".."
                    && text
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            };
            part(owner) && part(name)
        });
    if !repository_ok
        || request
            .remote_environment
            .as_deref()
            .is_some_and(|name| !plain(name) || name.contains('/'))
    {
        return Err(ValidationError::InvalidSyncTarget);
    }
    Ok(())
}

/// A sync link.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SyncLinkResponse {
    /// Its identifier.
    pub id: crate::SyncLinkId,
    /// The scope that owns it.
    pub scope: SecretScope,
    /// The environment mirrored; the base layer when absent.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
    /// The connection that reaches the platform.
    pub connection_id: ConnectionId,
    /// The repository on the platform.
    pub repository: String,
    /// The platform's environment of that repository.
    #[serde(default)]
    pub remote_environment: Option<String>,
    /// Which side is the source.
    pub direction: SyncDirection,
    /// Whether the destination loses what the source lacks.
    pub prune: bool,
    /// When it last ran.
    #[serde(default)]
    pub last_run_at: Option<DateTime<Utc>>,
    /// How the last run ended.
    #[serde(default)]
    pub last_status: Option<SyncStatus>,
    /// What went wrong, after a failed run.
    #[serde(default)]
    pub last_error: Option<String>,
    /// When it was created.
    pub created_at: DateTime<Utc>,
}

/// The links of one scope.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListSyncLinksResponse {
    /// The links.
    pub links: Vec<SyncLinkResponse>,
}

/// `DELETE /v1/{scope}/{id}/sync-links/{link_id}`: what was removed. The
/// platform keeps whatever it already holds.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeleteSyncLinkResponse {
    /// The removed link.
    pub id: crate::SyncLinkId,
}

/// What a step does.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SyncAction {
    /// The destination lacks it.
    Create,
    /// The destination holds another value.
    Update,
    /// The source lacks it and the link prunes.
    Delete,
    /// A push writes the secret.
    Put,
    /// A pull found a secret Magentos lacks and cannot read: set it by hand.
    Missing,
}

/// One name of a plan.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SyncStep {
    /// The variable or secret.
    pub name: String,
    /// What to do.
    pub action: SyncAction,
    /// A variable's new value, for `create` and `update`; never a secret's.
    #[serde(default)]
    pub value: Option<String>,
}

/// What a run would change, or changed.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SyncPlanResponse {
    /// Steps on variables.
    pub variables: Vec<SyncStep>,
    /// Steps on secrets.
    pub secrets: Vec<SyncStep>,
}

/// `POST …/sync-links/{link_id}/run`: the plan, and how far it got.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SyncRunResponse {
    /// What the run set out to do.
    pub plan: SyncPlanResponse,
    /// How many steps were applied.
    pub applied: u32,
    /// What failed, one line each; the run goes on past a failed step.
    pub failures: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(repository: &str, remote: Option<&str>) -> CreateSyncLinkRequest {
        CreateSyncLinkRequest {
            environment: None,
            connection_id: ConnectionId(uuid::Uuid::nil()),
            repository: repository.to_owned(),
            remote_environment: remote.map(str::to_owned),
            direction: SyncDirection::Push,
            prune: false,
        }
    }

    #[test]
    fn a_repository_is_owner_slash_name() {
        for good in ["acme/app", "a-b/c_d.e"] {
            assert!(
                validate_create_sync_link(&request(good, None)).is_ok(),
                "{good}"
            );
        }
        for bad in [
            "acme", "/app", "acme/", "a/b/c", "a b/c", "../app", "acme/..",
        ] {
            assert!(
                validate_create_sync_link(&request(bad, None)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_remote_environment_is_a_plain_name() {
        assert!(validate_create_sync_link(&request("a/b", Some("staging"))).is_ok());
        assert!(validate_create_sync_link(&request("a/b", Some("pr 42"))).is_ok());
        for bad in ["", "a/b", "x?y", "tab\there"] {
            assert!(
                validate_create_sync_link(&request("a/b", Some(bad))).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn directions_round_trip() {
        for direction in [SyncDirection::Push, SyncDirection::Pull] {
            assert_eq!(SyncDirection::parse(direction.as_str()), Some(direction));
        }
        assert_eq!(SyncDirection::parse("both"), None);
    }
}
