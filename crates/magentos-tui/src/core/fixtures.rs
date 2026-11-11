//! Sample API data for tests, at a fixed moment.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, TimeZone, Utc};
use magentos_contracts::{
    AgentId, ChangeId, ChangeKind, ChangeLogEntry, ChangeLogEntryId, ChangeResponse, FieldChange,
    LeaseResponse, Mrn, ProjectId, ProjectResponse, RepositoryId, RepositoryResponse, TaskId,
    TaskListItem, TaskResponse,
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

/// A project named `name`.
pub fn project(name: &str) -> ProjectResponse {
    let id = Uuid::new_v4();
    ProjectResponse {
        id: ProjectId(id),
        mrn: Mrn::new("project", id),
        name: name.to_owned(),
        owner: None,
        max_lease_seconds: 300,
        created_at: now(),
    }
}

/// A repository named `name` in `project`.
pub fn repository(project: ProjectId, name: &str) -> RepositoryResponse {
    let id = Uuid::new_v4();
    RepositoryResponse {
        id: RepositoryId(id),
        mrn: Mrn::new("repository", id),
        project_id: project,
        name: name.to_owned(),
        git_remote_url: format!("https://github.com/acme/{name}.git")
            .parse()
            .unwrap(),
        default_ref: "refs/heads/main".to_owned(),
        connection_id: None,
        created_at: now(),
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
