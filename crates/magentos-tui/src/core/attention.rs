//! What waits on the operator, worked out from the cached reads.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{ChangeId, LeaseResponse, TaskId, TaskListItem};

use super::store::Store;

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
            Kind::StuckLease { .. } | Kind::Failed | Kind::Blocked => (self.task_id, None),
        }
    }
}

/// Why an [`Item`] needs the operator, most urgent first.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The holder's lease ran out while the task still counts as leased: the
    /// agent likely stopped. Releasing it lets another agent claim it.
    StuckLease { lease_epoch: i64, holder: String },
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
            Self::Failed => 1,
            Self::Blocked => 2,
            Self::OpenChange { .. } => 3,
        }
    }

    /// Short label for lists.
    pub fn label(&self) -> &'static str {
        match self {
            Self::StuckLease { .. } => "stuck",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
            Self::OpenChange { .. } => "review",
        }
    }
}

/// Everything that waits on the operator at `now`, most urgent first, then
/// oldest first.
pub fn needs_you(store: &Store, now: DateTime<Utc>) -> Vec<Item> {
    let mut items: Vec<Item> = store
        .tasks()
        .iter()
        .filter_map(|item| task_item(item, now))
        .collect();
    items.extend(store.open_changes().iter().map(|change| Item {
        kind: Kind::OpenChange {
            change_id: change.id,
            status: change.status.clone(),
        },
        task_id: change.task_id,
        title: title(store, change.task_id),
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
            let lease = item
                .lease
                .as_ref()
                .filter(|lease| lease.expires_at <= now)?;
            Kind::StuckLease {
                lease_epoch: lease.epoch,
                holder: short_id(lease.holder_id.0),
            }
        }
        _ => return None,
    };
    let since = match &item.lease {
        Some(lease) if matches!(kind, Kind::StuckLease { .. }) => lease.expires_at,
        _ => task.created_at,
    };
    Some(Item {
        kind,
        task_id: task.id,
        title: task.title.clone(),
        since,
    })
}

fn title(store: &Store, task_id: TaskId) -> String {
    store
        .listed_task(task_id)
        .map_or_else(|| short_id(task_id.0), |item| item.task.title.clone())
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
pub(crate) mod tests {
    use chrono::{Duration, TimeZone, Utc};
    use magentos_contracts::{
        AgentId, ChangeId, ChangeResponse, LeaseResponse, RepositoryId, TaskId, TaskListItem,
        TaskResponse,
    };
    use uuid::Uuid;

    use super::{Kind, needs_you};
    use crate::core::{
        query::{Answer, Query},
        store::Store,
    };

    pub(crate) fn task(title: &str, status: &str, lease_ends_in: Option<i64>) -> TaskListItem {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();
        TaskListItem {
            task: TaskResponse {
                id: TaskId(Uuid::new_v4()),
                repository_id: RepositoryId(Uuid::new_v4()),
                title: title.to_owned(),
                base_sha: "a".repeat(40),
                status: status.to_owned(),
                version: 1,
                created_at: now - Duration::hours(1),
            },
            lease: lease_ends_in.map(|seconds| LeaseResponse {
                holder_id: AgentId(Uuid::new_v4()),
                epoch: 2,
                expires_at: now + Duration::seconds(seconds),
            }),
        }
    }

    #[test]
    fn stuck_leases_come_first_and_live_ones_are_not_listed() {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();
        let stuck = task("stuck", "claimed", Some(-30));
        let working = task("working", "running", Some(120));
        let failed = task("failed", "failed", None);
        let ready = task("ready", "ready", Some(-600));
        let change = ChangeResponse {
            id: ChangeId(Uuid::new_v4()),
            task_id: working.task.id,
            proposed_by: AgentId(Uuid::new_v4()),
            lease_epoch: 1,
            base_sha: "a".repeat(40),
            result_sha: "b".repeat(40),
            branch: "magentos/x".to_owned(),
            status: "proposed".to_owned(),
            version: 1,
            created_at: now - Duration::minutes(5),
        };
        let mut store = Store::default();
        store.seed(
            Query::Tasks,
            Answer::Tasks(vec![working, failed, stuck, ready]),
        );
        store.seed(Query::OpenChanges, Answer::OpenChanges(vec![change]));

        let items = needs_you(&store, now);

        let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["stuck", "failed", "working"]);
        assert!(matches!(
            items[0].kind,
            Kind::StuckLease { lease_epoch: 2, .. }
        ));
        assert!(matches!(items[2].kind, Kind::OpenChange { .. }));
    }
}
