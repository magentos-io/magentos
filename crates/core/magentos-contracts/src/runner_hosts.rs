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

use crate::{
    AgentId, OrganizationId, ProjectId, RepositoryId, RunnerOffer, TaskId, UserId, ValidationError,
};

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
    /// What the host accepts: hard limits on what is reserved for it.
    #[serde(default)]
    pub offer: RunnerOffer,
    /// The host's identity key, 64 hexadecimal characters (ADR 0019). The
    /// first key registered for a host is kept: a later registration with
    /// another key is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
}

/// `PUT /v1/runner-hosts/{host_id}/trust`: an operator trusts a host, or stops.
/// Only a trusted host's signature lets the server seal secrets to a key the
/// runner made.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TrustRunnerHostRequest {
    /// Whether the host is trusted.
    pub trusted: bool,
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
    /// What the host accepts.
    #[serde(default)]
    pub offer: RunnerOffer,
    /// Its identity key, 64 hexadecimal characters, when it has registered one.
    #[serde(default)]
    pub public_key: Option<String>,
    /// When an operator trusted it; absent while it is not trusted.
    #[serde(default)]
    pub trusted_at: Option<DateTime<Utc>>,
    /// The enabled agents that last said they run on it.
    pub agents: Vec<AgentId>,
    /// When the host first registered.
    pub registered_at: DateTime<Utc>,
    /// When an agent last registered it.
    pub reported_at: DateTime<Utc>,
    /// Its last availability report, while it is fresh: absent when the host
    /// has not reported within [`AVAILABILITY_STALE_SECONDS`].
    #[serde(default)]
    pub availability: Option<RunnerHostAvailability>,
}

/// How often a runner reports its host's availability.
pub const AVAILABILITY_INTERVAL_SECONDS: u32 = 30;
/// Past this age, three missed reports, a host's availability counts as
/// absent.
pub const AVAILABILITY_STALE_SECONDS: i64 = 3 * AVAILABILITY_INTERVAL_SECONDS as i64;
/// Most slots and warm repositories in one report.
pub const MAX_AVAILABILITY_ENTRIES: usize = 64;

/// `PUT /v1/runner-hosts/{host_id}/availability`: what a host's slots are
/// doing, as its runner sees it. Reported, never proven: placement takes
/// `busy_until` as a hint only.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportAvailabilityRequest {
    /// One per agent session on the host.
    pub slots: Vec<SlotReport>,
    /// Capacity not held by a running task, such as `memory = "6gib"`.
    #[serde(default)]
    pub free_capacity: BTreeMap<String, String>,
    /// Repositories the host has a copy of, so a task of theirs starts warm.
    #[serde(default)]
    pub warm_repositories: Vec<RepositoryId>,
    /// How busy the host is, as percentages such as `cpu_percent`. For
    /// display only. Left out when empty, since an older server refuses it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub load: BTreeMap<String, u32>,
}

/// What one slot, an agent session, is doing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SlotReport {
    /// The agent the slot runs; it must run on the host.
    pub agent_id: AgentId,
    /// The task it works on; none when idle.
    #[serde(default)]
    pub task_id: Option<TaskId>,
    /// When the runner expects the slot to be free: the latest the task may
    /// run. Absent when idle.
    #[serde(default)]
    pub busy_until: Option<DateTime<Utc>>,
}

/// A host's last availability report.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunnerHostAvailability {
    /// What the runner reported.
    #[serde(flatten)]
    pub report: ReportAvailabilityRequest,
    /// When it last reported, even if nothing changed.
    pub reported_at: DateTime<Utc>,
}

impl RunnerHostAvailability {
    /// Whether the report is recent enough to count at `now`.
    pub fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        now.signed_duration_since(self.reported_at).num_seconds() <= AVAILABILITY_STALE_SECONDS
    }
}

/// A [`RunnerHostAvailabilityReported`].
pub const RUNNER_HOST_AVAILABILITY_REPORTED: &str =
    "io.magentos.runner_host.availability_reported.v1";

/// A host's availability changed, as one of its agents reported it. Recorded
/// only when the report differs from the previous one. Reported, never
/// proven: no decision may rest on it alone.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct RunnerHostAvailabilityReported {
    /// The host.
    pub host_id: RunnerHostId,
    /// The agent that reported it.
    pub agent_id: AgentId,
    /// When.
    pub reported_at: DateTime<Utc>,
    /// One per agent session on the host, with the agent's project.
    pub slots: Vec<ReportedSlot>,
    /// Capacity no running task holds.
    #[serde(default)]
    pub free_capacity: BTreeMap<String, String>,
    /// Repositories the host has a copy of.
    #[serde(default)]
    pub warm_repositories: Vec<RepositoryId>,
}

/// One slot of a [`RunnerHostAvailabilityReported`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct ReportedSlot {
    /// The agent the slot runs.
    pub agent_id: AgentId,
    /// The agent's project.
    pub project_id: ProjectId,
    /// The task it works on; none when idle.
    #[serde(default)]
    pub task_id: Option<TaskId>,
    /// When the runner expects the slot to be free.
    #[serde(default)]
    pub busy_until: Option<DateTime<Utc>>,
}

/// The JSON Schema of the `data` of each runner host event the bus carries
/// typed, by event type, as `docs/events/` publishes them.
#[cfg(feature = "schemars")]
pub fn runner_host_event_schemas() -> Vec<(&'static str, schemars::Schema)> {
    vec![(
        RUNNER_HOST_AVAILABILITY_REPORTED,
        schemars::schema_for!(RunnerHostAvailabilityReported),
    )]
}

/// Checks an availability report: at most [`MAX_AVAILABILITY_ENTRIES`] slots
/// and warm repositories, one slot per agent, a busy slot with a task, and
/// capacity facts named and valued as a registration's.
pub fn validate_report_availability(
    request: &ReportAvailabilityRequest,
) -> Result<(), ValidationError> {
    if request.slots.len() > MAX_AVAILABILITY_ENTRIES
        || request.warm_repositories.len() > MAX_AVAILABILITY_ENTRIES
    {
        return Err(ValidationError::InvalidRunnerHost(
            "a report holds at most 64 slots and 64 warm repositories",
        ));
    }
    if request.load.len() > MAX_LOAD_MEASURES
        || request
            .load
            .iter()
            .any(|(name, value)| name.len() > 32 || *value > 10_000)
    {
        return Err(ValidationError::InvalidRunnerHost(
            "a report holds at most 8 load measures, each at most 10000 percent",
        ));
    }
    let mut agents = std::collections::HashSet::new();
    for slot in &request.slots {
        if !agents.insert(slot.agent_id) {
            return Err(ValidationError::InvalidRunnerHost(
                "a report holds one slot per agent",
            ));
        }
        if slot.busy_until.is_some() && slot.task_id.is_none() {
            return Err(ValidationError::InvalidRunnerHost(
                "a busy slot names its task",
            ));
        }
    }
    validate_register_runner_host(&RegisterRunnerHostRequest {
        name: "report".to_owned(),
        capacity: request.free_capacity.clone(),
        ..RegisterRunnerHostRequest::default()
    })
}

/// Runner hosts, most recently reported first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunnerHostList {
    /// The hosts.
    pub hosts: Vec<RunnerHostResponse>,
}

/// Most load measures in an availability report.
pub const MAX_LOAD_MEASURES: usize = 8;

/// Checks a host's registration: a printable name, and at most
/// [`MAX_RUNNER_HOST_FACTS`] facts per kind, each named in lower case
/// (`a-z`, digits, `_`, `-`, `.`) with a short printable value.
pub fn validate_register_runner_host(
    request: &RegisterRunnerHostRequest,
) -> Result<(), ValidationError> {
    if let Some(key) = &request.public_key
        && crate::parse_recipient(key).is_none()
    {
        return Err(ValidationError::InvalidHostKey);
    }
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
            offer: RunnerOffer::default(),
            public_key: None,
        }
    }

    #[test]
    fn an_availability_report_has_one_slot_per_agent() {
        let agent = AgentId(Uuid::nil());
        let idle = SlotReport {
            agent_id: agent,
            task_id: None,
            busy_until: None,
        };
        let valid = ReportAvailabilityRequest {
            slots: vec![idle.clone()],
            free_capacity: BTreeMap::from([("memory".to_owned(), "6gib".to_owned())]),
            warm_repositories: vec![RepositoryId(Uuid::nil())],
            load: BTreeMap::from([("cpu_percent".to_owned(), 40)]),
        };
        assert_eq!(validate_report_availability(&valid), Ok(()));
        for invalid in [
            ReportAvailabilityRequest {
                load: BTreeMap::from([("cpu_percent".to_owned(), 10_001)]),
                ..valid.clone()
            },
            ReportAvailabilityRequest {
                slots: vec![idle.clone(), idle.clone()],
                ..valid.clone()
            },
            ReportAvailabilityRequest {
                slots: vec![SlotReport {
                    busy_until: Some(Utc::now()),
                    ..idle.clone()
                }],
                ..valid.clone()
            },
            ReportAvailabilityRequest {
                free_capacity: BTreeMap::from([("Memory".to_owned(), "1".to_owned())]),
                ..valid.clone()
            },
        ] {
            assert!(
                validate_report_availability(&invalid).is_err(),
                "{invalid:?}"
            );
        }
        let report = RunnerHostAvailability {
            report: valid,
            reported_at: Utc::now() - chrono::Duration::seconds(AVAILABILITY_STALE_SECONDS + 1),
        };
        assert!(!report.is_fresh(Utc::now()), "three missed reports");
        assert!(report.is_fresh(report.reported_at));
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
