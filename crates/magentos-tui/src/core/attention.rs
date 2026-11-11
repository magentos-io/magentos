//! What waits on the operator, worked out from the cached reads.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{AgentId, ChangeId, ChangeResponse, LeaseResponse, TaskId, TaskListItem};

/// Task states in which a live lease is expected.
const LEASED_STATES: [&str; 2] = ["claimed", "running"];

/// One thing the operator should look at.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub task_id: TaskId,
    /// Title of the task, or its ID when the task is not listed.
    pub title: String,
    /// When the situation began, to sort the oldest first.
    pub since: DateTime<Utc>,
}

/// What tells one [`Item`] from another while the list changes: the task,
/// and the change for a change waiting on review.
pub type ItemKey = (TaskId, Option<ChangeId>);

impl Item {
    /// The item's identity, for keeping it selected.
    pub fn key(&self) -> ItemKey {
        match &self.kind {
            Kind::OpenChange { change_id, .. } => (self.task_id, Some(*change_id)),
            Kind::StuckLease { .. } | Kind::Silent { .. } | Kind::Failed | Kind::Blocked => {
                (self.task_id, None)
            }
        }
    }
}

/// Why an [`Item`] needs the operator, most urgent first.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The holder's lease ran out while the task still counts as leased: the
    /// agent likely stopped. Releasing it lets another agent claim it.
    StuckLease { lease_epoch: i64, holder: AgentId },
    /// The lease still holds, but its holder let the time to renew pass: it
    /// may have stopped. The lease lapses on its own at `lapses_at`.
    Silent {
        lease_epoch: i64,
        holder: AgentId,
        lapses_at: DateTime<Utc>,
    },
    /// The task failed after using up its attempts.
    Failed,
    /// The task waits on something outside the agents' reach.
    Blocked,
    /// A change waits for review or the checks.
    OpenChange { change_id: ChangeId, status: String },
}

impl Kind {
    fn rank(&self) -> u8 {
        match self {
            Self::StuckLease { .. } => 0,
            Self::Silent { .. } => 1,
            // Checks passed: only the operator stands between it and merging.
            Self::OpenChange { status, .. } if status == "validated" => 2,
            Self::Failed => 3,
            Self::Blocked => 4,
            Self::OpenChange { .. } => 5,
        }
    }

    /// Whether it is about a lease whose holder may have stopped.
    pub fn is_lease(&self) -> bool {
        matches!(self, Self::StuckLease { .. } | Self::Silent { .. })
    }

    /// Short label for lists.
    pub fn label(&self) -> &'static str {
        match self {
            Self::StuckLease { .. } => "stuck",
            Self::Silent { .. } => "silent",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
            Self::OpenChange { status, .. } if status == "validated" => "approve",
            Self::OpenChange { .. } => "review",
        }
    }
}

/// Everything that waits on the operator at `now`, most urgent first, then
/// oldest first: among `tasks`, and the `open_changes`, whose task `title`
/// names.
pub fn needs_you(
    tasks: &[TaskListItem],
    open_changes: &[ChangeResponse],
    title: impl Fn(TaskId) -> String,
    now: DateTime<Utc>,
) -> Vec<Item> {
    let mut items: Vec<Item> = tasks
        .iter()
        .filter_map(|item| task_item(item, now))
        .collect();
    items.extend(open_changes.iter().map(|change| Item {
        kind: Kind::OpenChange {
            change_id: change.id,
            status: change.status.clone(),
        },
        task_id: change.task_id,
        title: title(change.task_id),
        since: change.created_at,
    }));
    items.sort_by(|a, b| {
        a.kind
            .rank()
            .cmp(&b.kind.rank())
            .then(a.since.cmp(&b.since))
    });
    items
}

fn task_item(item: &TaskListItem, now: DateTime<Utc>) -> Option<Item> {
    let task = &item.task;
    let kind = match task.status.as_str() {
        "failed" => Kind::Failed,
        "blocked" => Kind::Blocked,
        status if LEASED_STATES.contains(&status) => {
            let lease = item.lease.as_ref()?;
            if lease.expires_at <= now {
                Kind::StuckLease {
                    lease_epoch: lease.epoch,
                    holder: lease.holder_id,
                }
            } else if lease.renew_before().is_some_and(|due| due <= now) {
                Kind::Silent {
                    lease_epoch: lease.epoch,
                    holder: lease.holder_id,
                    lapses_at: lease.expires_at,
                }
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let since = match (&item.lease, &kind) {
        (Some(lease), Kind::StuckLease { .. }) => lease.expires_at,
        (Some(lease), Kind::Silent { .. }) => lease.renew_before().unwrap_or(lease.expires_at),
        _ => task.created_at,
    };
    Some(Item {
        kind,
        task_id: task.id,
        title: task.title.clone(),
        since,
    })
}

/// Whether `lease` still protects its holder at `now`, and for how long.
pub fn lease_left(lease: &LeaseResponse, now: DateTime<Utc>) -> Option<Duration> {
    let left = lease.expires_at - now;
    (left > Duration::zero()).then_some(left)
}

/// The first eight characters of an ID, as the console shows IDs.
pub fn short_id(id: uuid::Uuid) -> String {
    id.to_string()[..8].to_owned()
}

#[cfg(test)]
mod tests {
    use super::{Kind, needs_you, short_id};
    use crate::core::fixtures::{change, now, task};

    #[test]
    fn stuck_leases_come_first_and_live_ones_are_not_listed() {
        let now = now();
        let stuck = task("stuck", "claimed", Some(-30));
        let working = task("working", "running", Some(120));
        let failed = task("failed", "failed", None);
        let ready = task("ready", "ready", Some(-600));
        let change = change(working.task.id, "proposed");
        let tasks = [working, failed, stuck, ready];
        let title = |id| {
            tasks
                .iter()
                .find(|item| item.task.id == id)
                .map_or_else(|| short_id(id.0), |item| item.task.title.clone())
        };

        let items = needs_you(&tasks, &[change], title, now);

        let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["stuck", "failed", "working"]);
        assert!(matches!(
            items[0].kind,
            Kind::StuckLease { lease_epoch: 2, .. }
        ));
        assert!(matches!(items[2].kind, Kind::OpenChange { .. }));
    }

    #[test]
    fn a_holder_past_its_renewal_time_is_silent_before_its_lease_lapses() {
        let now = now();
        let mut silent = task("silent", "claimed", Some(60));
        let mut renewing = task("renewing", "running", Some(240));
        // Both were granted 300 seconds; one renewed 4 minutes ago, the
        // other a minute ago.
        for (item, ago) in [(&mut silent, 240), (&mut renewing, 60)] {
            item.lease.as_mut().unwrap().renewed_at = Some(now - chrono::Duration::seconds(ago));
        }
        let validated = change(renewing.task.id, "validated");
        let failed = task("failed", "failed", None);
        let tasks = [renewing, failed, silent];

        let items = needs_you(&tasks, &[validated], |id| short_id(id.0), now);

        let labels: Vec<&str> = items.iter().map(|item| item.kind.label()).collect();
        assert_eq!(labels, ["silent", "approve", "failed"]);
        assert!(matches!(
            items[0].kind,
            Kind::Silent { lapses_at, .. } if lapses_at == now + chrono::Duration::seconds(60)
        ));
    }
}
