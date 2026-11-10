//! Which cached reads a committed transaction makes stale.

use std::collections::HashSet;

use magentos_contracts::{ChangeLogCommit, TaskId};

use super::query::Query;

/// Tables whose rows a task screen shows. Each files its rows under the task
/// they belong to, so a commit names the tasks it touched.
const TASK_TABLES: [&str; 5] = [
    "tasks",
    "leases",
    "changes",
    "resource_tags",
    "task_external_links",
];

/// The queries `commit` may have changed the answer of.
///
/// Every resource an entry is filed under is treated as a possible task: a
/// query about an ID that is not a task matches nothing in the store.
pub fn affected(commit: &ChangeLogCommit) -> Vec<Query> {
    let mut queries = Vec::new();
    for entry in &commit.entries {
        if !TASK_TABLES.contains(&entry.table.as_str()) {
            continue;
        }
        queries.push(Query::Tasks);
        if entry.table == "changes" || entry.table == "tasks" {
            queries.push(Query::OpenChanges);
        }
        for &resource in &entry.resources {
            let task = TaskId(resource);
            queries.extend([
                Query::Task(task),
                Query::Changes(task),
                Query::History(task),
                Query::Tags(task),
            ]);
        }
    }
    let mut seen = HashSet::new();
    queries.retain(|query| seen.insert(*query));
    queries
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use magentos_contracts::{
        ChangeKind, ChangeLogCommit, ChangeLogEntry, ChangeLogEntryId, ChangeLogPosition, TaskId,
    };
    use uuid::Uuid;

    use super::affected;
    use crate::core::query::Query;

    fn commit(entries: &[(&str, Vec<Uuid>)]) -> ChangeLogCommit {
        ChangeLogCommit {
            position: ChangeLogPosition(1),
            transaction_id: 1,
            committed_at: chrono::Utc::now(),
            entries: entries
                .iter()
                .map(|(table, resources)| ChangeLogEntry {
                    id: ChangeLogEntryId(1),
                    occurred_at: chrono::Utc::now(),
                    transaction_id: 1,
                    table: (*table).to_owned(),
                    record_key: "{}".to_owned(),
                    change: ChangeKind::Update,
                    resources: resources.clone(),
                    actor_kind: None,
                    actor: None,
                    request_id: None,
                    operation: None,
                    before: None,
                    after: None,
                    delta: BTreeMap::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn a_lease_change_refreshes_the_list_and_its_task() {
        let task = Uuid::new_v4();

        let queries = affected(&commit(&[("leases", vec![task])]));

        for query in [
            Query::Tasks,
            Query::Task(TaskId(task)),
            Query::Changes(TaskId(task)),
            Query::History(TaskId(task)),
        ] {
            assert!(queries.contains(&query), "{query:?}");
        }
        assert!(!queries.contains(&Query::OpenChanges));
    }

    #[test]
    fn a_tag_change_refreshes_its_tasks_tags() {
        let task = Uuid::new_v4();

        let queries = affected(&commit(&[("resource_tags", vec![task])]));

        assert!(queries.contains(&Query::Tags(TaskId(task))));
    }

    #[test]
    fn a_proposal_refreshes_the_open_changes() {
        let queries = affected(&commit(&[(
            "changes",
            vec![Uuid::new_v4(), Uuid::new_v4()],
        )]));

        assert!(queries.contains(&Query::OpenChanges));
    }

    #[test]
    fn rows_no_screen_shows_refresh_nothing() {
        assert!(affected(&commit(&[("users", vec![Uuid::new_v4()])])).is_empty());
    }
}
