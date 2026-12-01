//! Runner hosts: the machines `magentos run` works on. A host holds the
//! capacity (cores, memory, accelerators) its agents share, so placement
//! counts it once per host, never once per agent, even when the agents work
//! for different projects.
//!
//! Everything a host says about itself is *reported*: runners are untrusted,
//! so a host's facts may restrict where work goes, never widen what an agent
//! may do.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{AgentId, OrganizationId, ProjectId, UserId, ValidationError};

/// Opaque identifier of a runner host, chosen by the host itself and kept
/// between its runs.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunnerHostId(pub Uuid);

/// Longest host name.
pub const MAX_RUNNER_HOST_NAME_LENGTH: usize = 100;
/// Most entries in each of a host's `hardware`, `capacity`, and `software`.
pub const MAX_RUNNER_HOST_FACTS: usize = 32;
/// Longest fact name.
pub const MAX_RUNNER_HOST_FACT_NAME: usize = 64;
/// Longest fact value.
pub const MAX_RUNNER_HOST_FACT_VALUE: usize = 100;

/// `PUT /v1/runner-hosts/{host_id}`: what a host says about itself. The
/// calling agent is linked to the host.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RegisterRunnerHostRequest {
    /// Display name, such as the machine's host name.
    pub name: String,
    /// Facts about the machine, such as `arch = "arm64"` or
    /// `gpu = "nvidia-l4"`.
    #[serde(default)]
    pub hardware: BTreeMap<String, String>,
    /// Quantities its agents share, such as `cpu = "8"` or
    /// `memory = "16gb"`.
    #[serde(default)]
    pub capacity: BTreeMap<String, String>,
    /// Installed versions, such as `rust = "1.90"`.
    #[serde(default)]
    pub software: BTreeMap<String, String>,
}

/// Who a runner host belongs to: the owner of the project of the agent that
/// registered it, or that project itself when the project has no owner.
/// Only agents of projects with the same owner may join the host.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(tag = "owner_type", content = "owner_id", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum RunnerHostOwner {
    /// An organization's projects share the host.
    Organization(OrganizationId),
    /// A user's projects share the host.
    User(UserId),
    /// A project without an owner has the host to itself.
    Project(ProjectId),
}

/// A runner host as the API reports it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunnerHostResponse {
    /// Stable identifier, chosen by the host.
    pub id: RunnerHostId,
    /// Who the host belongs to.
    pub owner: RunnerHostOwner,
    /// Display name.
    pub name: String,
    /// Reported facts about the machine.
    pub hardware: BTreeMap<String, String>,
    /// Reported quantities its agents share.
    pub capacity: BTreeMap<String, String>,
    /// Reported versions.
    pub software: BTreeMap<String, String>,
    /// The enabled agents that last said they run on it.
    pub agents: Vec<AgentId>,
    /// When the host first registered.
    pub registered_at: DateTime<Utc>,
    /// When an agent last registered it.
    pub reported_at: DateTime<Utc>,
}

/// Runner hosts, most recently reported first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunnerHostList {
    /// The hosts.
    pub hosts: Vec<RunnerHostResponse>,
}

/// Checks a host's registration: a printable name, and at most
/// [`MAX_RUNNER_HOST_FACTS`] facts per kind, each named in lower case
/// (`a-z`, digits, `_`, `-`, `.`) with a short printable value.
pub fn validate_register_runner_host(
    request: &RegisterRunnerHostRequest,
) -> Result<(), ValidationError> {
    let name = request.name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_RUNNER_HOST_NAME_LENGTH
        || name.chars().any(char::is_control)
    {
        return Err(ValidationError::InvalidRunnerHost(
            "name must be 1 to 100 printable characters",
        ));
    }
    for facts in [&request.hardware, &request.capacity, &request.software] {
        if facts.len() > MAX_RUNNER_HOST_FACTS {
            return Err(ValidationError::InvalidRunnerHost(
                "a host reports at most 32 facts of each kind",
            ));
        }
        for (key, value) in facts {
            if !valid_fact_name(key) {
                return Err(ValidationError::InvalidRunnerHost(
                    "a fact name is 1 to 64 of a-z, 0-9, _, -, and ., starting with a letter or \
                     digit",
                ));
            }
            if value.trim().is_empty()
                || value.chars().count() > MAX_RUNNER_HOST_FACT_VALUE
                || value.chars().any(char::is_control)
            {
                return Err(ValidationError::InvalidRunnerHost(
                    "a fact value must be 1 to 100 printable characters",
                ));
            }
        }
    }
    Ok(())
}

fn valid_fact_name(key: &str) -> bool {
    let mut chars = key.chars();
    key.len() <= MAX_RUNNER_HOST_FACT_NAME
        && chars
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> RegisterRunnerHostRequest {
        RegisterRunnerHostRequest {
            name: "build-1".to_owned(),
            hardware: BTreeMap::from([("arch".to_owned(), "arm64".to_owned())]),
            capacity: BTreeMap::from([("memory".to_owned(), "16gb".to_owned())]),
            software: BTreeMap::new(),
        }
    }

    #[test]
    fn a_registration_names_its_host_and_facts_plainly() {
        assert_eq!(validate_register_runner_host(&request()), Ok(()));
        let invalid = [
            RegisterRunnerHostRequest {
                name: " ".to_owned(),
                ..request()
            },
            RegisterRunnerHostRequest {
                name: "a\nb".to_owned(),
                ..request()
            },
            RegisterRunnerHostRequest {
                hardware: BTreeMap::from([("GPU".to_owned(), "l4".to_owned())]),
                ..request()
            },
            RegisterRunnerHostRequest {
                hardware: BTreeMap::from([(".gpu".to_owned(), "l4".to_owned())]),
                ..request()
            },
            RegisterRunnerHostRequest {
                capacity: BTreeMap::from([("cpu".to_owned(), " ".to_owned())]),
                ..request()
            },
            RegisterRunnerHostRequest {
                software: (0..=MAX_RUNNER_HOST_FACTS)
                    .map(|index| (format!("tool{index}"), "1".to_owned()))
                    .collect(),
                ..request()
            },
        ];
        for request in invalid {
            assert!(
                validate_register_runner_host(&request).is_err(),
                "{request:?}"
            );
        }
    }
}
