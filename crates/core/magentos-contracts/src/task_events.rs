//! Payloads of the events that make up a task's lifecycle: each claim, renewal,
//! release, lapse, and proposal of a lease, and how the task ended.
//!
//! These types are the contract between the control plane, which records the
//! events, and every consumer of the bus, such as the analytics service. A
//! field may be added, with a default for events recorded before it existed;
//! removing or changing one needs a new event version.
//!
//! Together they describe every attempt: an attempt is opened by
//! [`TaskClaimed`] and closed by [`TaskReleased`], [`TaskLeaseExpired`], or
//! the end of its change ([`TaskChangeEnded`], or [`TaskRequeued`] by a
//! change), all naming the same `lease_epoch`. A holder may still release a
//! lease that lapsed, so two may close one attempt: the first one counts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{AgentId, ChangeId, ProjectId, RepositoryId, TaskId, UserId};

/// A [`TaskClaimed`].
pub const TASK_CLAIMED: &str = "io.magentos.task.claimed.v1";
/// A [`TaskLeaseRenewed`].
pub const TASK_LEASE_RENEWED: &str = "io.magentos.task.lease_renewed.v1";
/// A [`TaskReleased`].
pub const TASK_RELEASED: &str = "io.magentos.task.released.v1";
/// A [`TaskLeaseExpired`].
pub const TASK_LEASE_EXPIRED: &str = "io.magentos.task.lease_expired.v1";
/// A [`TaskChangeProposed`].
pub const TASK_CHANGE_PROPOSED: &str = "io.magentos.task.change_proposed.v1";
/// The task's change was integrated: a [`TaskChangeEnded`].
pub const TASK_COMPLETED: &str = "io.magentos.task.completed.v1";
/// The task's change ended without integration and no attempt is left: a
/// [`TaskChangeEnded`].
pub const TASK_FAILED: &str = "io.magentos.task.failed.v1";
/// The task is ready again: a [`TaskRequeued`].
pub const TASK_REQUEUED: &str = "io.magentos.task.requeued.v1";

/// An agent claimed a task: a new lease, and a new attempt.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskClaimed {
    /// The task.
    pub task_id: TaskId,
    /// The agent now holding the lease.
    pub agent_id: AgentId,
    /// The agent's harness profile at the claim, if it declared one.
    pub harness: Option<String>,
    /// The agent's model profile at the claim, if it declared one.
    pub model: Option<String>,
    /// The new lease's epoch.
    pub lease_epoch: i64,
    /// When the lease lapses unless renewed.
    pub expires_at: DateTime<Utc>,
    /// The task's repository; absent from events recorded before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<RepositoryId>,
    /// The repository's project; absent from events recorded before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Which attempt of the task this is, from 1; absent from events recorded
    /// before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
}

/// The holder extended its lease.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskLeaseRenewed {
    /// The task.
    pub task_id: TaskId,
    /// The holder.
    pub agent_id: AgentId,
    /// The lease's epoch.
    pub lease_epoch: i64,
    /// The new expiry.
    pub expires_at: DateTime<Utc>,
}

/// Who gave a task back.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReleasedBy {
    /// The holder itself.
    Agent,
    /// An operator, on the holder's behalf.
    Operator,
}

/// The lease ended by a release, and the task is ready again.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskReleased {
    /// The task.
    pub task_id: TaskId,
    /// The holder of the released lease.
    pub agent_id: AgentId,
    /// The released lease's epoch.
    pub lease_epoch: i64,
    /// Who released it.
    pub released_by: ReleasedBy,
}

/// The lease lapsed: its holder neither renewed, released, nor proposed in
/// time. Recorded once per lease, by the claim that takes the task over or by
/// the worker's sweep, whichever comes first.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskLeaseExpired {
    /// The task.
    pub task_id: TaskId,
    /// The holder of the lapsed lease.
    pub agent_id: AgentId,
    /// The lapsed lease's epoch.
    pub lease_epoch: i64,
    /// When it lapsed, which is earlier than the event's time.
    pub expired_at: DateTime<Utc>,
}

/// The holder proposed a change for its lease.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskChangeProposed {
    /// The task.
    pub task_id: TaskId,
    /// The change created.
    pub change_id: ChangeId,
    /// The holder.
    pub agent_id: AgentId,
    /// The lease's epoch.
    pub lease_epoch: i64,
    /// The proposed commit.
    pub result_sha: String,
}

/// The task's change ended, and so did the lease it was proposed under:
/// [`TASK_COMPLETED`], [`TASK_FAILED`], or, through [`TaskRequeued`],
/// requeued for another attempt.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskChangeEnded {
    /// The change.
    pub change_id: ChangeId,
    /// The task.
    pub task_id: TaskId,
    /// The task's status after the change ended.
    pub status: String,
    /// Why the change was not integrated, if it was not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The epoch of the lease the change was proposed under; absent from events
    /// recorded before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_epoch: Option<i64>,
}

/// The task is ready to be claimed again.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct TaskRequeued {
    /// The task.
    pub task_id: TaskId,
    /// What requeued it.
    #[serde(flatten)]
    pub cause: RequeueCause,
}

/// What requeued a task, in the `requeued_by` field.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(tag = "requeued_by", rename_all = "snake_case")]
pub enum RequeueCause {
    /// An operator gave a finished task more attempts.
    Operator {
        /// The user the operator acted as, if any.
        actor: Option<UserId>,
        /// The task's status before.
        from: String,
        /// Attempts spent so far.
        attempts: u32,
        /// The new attempt budget.
        max_attempts: u32,
    },
    /// Its change ended without integration and attempts are left.
    Change {
        /// The change.
        change_id: ChangeId,
        /// The task's status after the change ended.
        status: String,
        /// Why the change was not integrated.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// The epoch of the lease the change was proposed under; absent from
        /// events recorded before it existed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lease_epoch: Option<i64>,
    },
}

/// The JSON Schema of the `data` of each task lifecycle event, by event type,
/// as `docs/events/` publishes them for consumers of the bus.
#[cfg(feature = "schemars")]
pub fn task_event_schemas() -> Vec<(&'static str, schemars::Schema)> {
    vec![
        (TASK_CLAIMED, schemars::schema_for!(TaskClaimed)),
        (TASK_LEASE_RENEWED, schemars::schema_for!(TaskLeaseRenewed)),
        (TASK_RELEASED, schemars::schema_for!(TaskReleased)),
        (TASK_LEASE_EXPIRED, schemars::schema_for!(TaskLeaseExpired)),
        (
            TASK_CHANGE_PROPOSED,
            schemars::schema_for!(TaskChangeProposed),
        ),
        (TASK_COMPLETED, schemars::schema_for!(TaskChangeEnded)),
        (TASK_FAILED, schemars::schema_for!(TaskChangeEnded)),
        (TASK_REQUEUED, schemars::schema_for!(TaskRequeued)),
        (
            crate::TASK_RESERVED,
            schemars::schema_for!(crate::TaskReserved),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn id() -> Uuid {
        Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap()
    }

    #[test]
    fn a_claim_recorded_before_the_new_fields_still_reads() {
        let claimed: TaskClaimed = serde_json::from_value(json!({
            "task_id": id(),
            "agent_id": id(),
            "harness": null,
            "model": "m",
            "lease_epoch": 2,
            "expires_at": "2026-11-22T10:00:00Z",
        }))
        .unwrap();

        assert_eq!(claimed.lease_epoch, 2);
        assert_eq!(claimed.repository_id, None);
        assert_eq!(claimed.attempt, None);
    }

    #[test]
    fn an_operator_requeue_keeps_its_recorded_shape() {
        let requeued = TaskRequeued {
            task_id: TaskId(id()),
            cause: RequeueCause::Operator {
                actor: None,
                from: "failed".to_owned(),
                attempts: 3,
                max_attempts: 4,
            },
        };

        assert_eq!(
            serde_json::to_value(&requeued).unwrap(),
            json!({
                "task_id": id(),
                "requeued_by": "operator",
                "actor": null,
                "from": "failed",
                "attempts": 3,
                "max_attempts": 4,
            })
        );
    }

    #[test]
    fn a_requeue_by_a_change_names_the_change_and_the_lease() {
        let value = json!({
            "task_id": id(),
            "requeued_by": "change",
            "change_id": id(),
            "status": "ready",
            "reason": "checks failed",
            "lease_epoch": 1,
        });

        let requeued: TaskRequeued = serde_json::from_value(value.clone()).unwrap();

        assert!(matches!(
            &requeued.cause,
            RequeueCause::Change {
                lease_epoch: Some(1),
                ..
            }
        ));
        assert_eq!(serde_json::to_value(&requeued).unwrap(), value);
    }

    #[test]
    fn a_lapse_names_when_the_lease_lapsed() {
        let expired_at = Utc.with_ymd_and_hms(2026, 11, 22, 10, 0, 0).unwrap();
        let expired = TaskLeaseExpired {
            task_id: TaskId(id()),
            agent_id: AgentId(id()),
            lease_epoch: 3,
            expired_at,
        };

        assert_eq!(
            serde_json::to_value(&expired).unwrap()["expired_at"],
            "2026-11-22T10:00:00Z"
        );
    }
}
