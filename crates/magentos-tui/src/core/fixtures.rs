//! Sample API data for tests, at a fixed moment.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, TimeZone, Utc};
use magentos_contracts::{
    AgentId, ChangeId, ChangeKind, ChangeLogEntry, ChangeLogEntryId, ChangeResponse, FieldChange,
    LeaseResponse, RepositoryId, TaskId, TaskListItem, TaskResponse,
};
use serde_json::Value;
use uuid::Uuid;

/// The moment every fixture is relative to.
pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap()
}

/// A listed task created an hour ago, with a lease at epoch 2 that ends
/// `lease_ends_in` seconds from [`now`], if any.
pub fn task(title: &str, status: &str, lease_ends_in: Option<i64>) -> TaskListItem {
    TaskListItem {
        task: TaskResponse {
            id: TaskId(Uuid::new_v4()),
            repository_id: RepositoryId(Uuid::new_v4()),
            title: title.to_owned(),
            base_sha: "a".repeat(40),
            status: status.to_owned(),
            version: 1,
            created_at: now() - Duration::hours(1),
        },
        lease: lease_ends_in.map(|seconds| LeaseResponse {
            holder_id: AgentId(Uuid::new_v4()),
            epoch: 2,
            expires_at: now() + Duration::seconds(seconds),
            holder_harness: None,
            holder_model: None,
        }),
    }
}

/// A change of `task` proposed five minutes ago.
pub fn change(task: TaskId, status: &str) -> ChangeResponse {
    ChangeResponse {
        id: ChangeId(Uuid::new_v4()),
        task_id: task,
        proposed_by: AgentId(Uuid::new_v4()),
        lease_epoch: 1,
        agent_harness: None,
        agent_model: None,
        base_sha: "a".repeat(40),
        result_sha: "b".repeat(40),
        branch: "magentos/fix-login".to_owned(),
        status: status.to_owned(),
        version: 1,
        created_at: now() - Duration::minutes(5),
    }
}

/// An entry `id` of the change log: `change` to a row of `table` filed under
/// `resources`, with `fields` as `(name, before, after)`.
pub fn entry(
    id: i64,
    table: &str,
    change: ChangeKind,
    resources: &[Uuid],
    fields: &[(&str, Value, Value)],
) -> ChangeLogEntry {
    ChangeLogEntry {
        id: ChangeLogEntryId(id),
        occurred_at: now() - Duration::minutes(1),
        transaction_id: id,
        table: table.to_owned(),
        record_key: "{}".to_owned(),
        change,
        resources: resources.to_vec(),
        actor_kind: None,
        actor: None,
        request_id: None,
        operation: None,
        before: None,
        after: None,
        delta: fields
            .iter()
            .map(|(name, before, after)| {
                let change = FieldChange {
                    before: before.clone(),
                    after: after.clone(),
                };
                ((*name).to_owned(), change)
            })
            .collect::<BTreeMap<_, _>>(),
    }
}
