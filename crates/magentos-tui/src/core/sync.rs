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
/// Tables the scope is chosen from.
const CATALOG_TABLES: [&str; 2] = ["projects", "repositories"];

/// What one commit may have made stale.
#[derive(Debug, Default, PartialEq)]
pub struct Affected {
    /// Every task list, whatever its scope and filter.
    pub lists: bool,
    /// Every list of open changes.
    pub open_changes: bool,
    /// The projects and repositories.
    pub catalog: bool,
    /// The tasks whose own reads are stale.
    pub tasks: HashSet<TaskId>,
}

impl Affected {
    /// Whether the answer of `query` may have changed.
    pub fn touches(&self, query: &Query) -> bool {
        match query {
            Query::Tasks(_) | Query::Attention(_) => self.lists,
            Query::OpenChanges(_) => self.open_changes,
            Query::Projects | Query::Repositories => self.catalog,
            Query::Task(id) | Query::Changes(id) | Query::History(id) | Query::Tags(id) => {
                self.tasks.contains(id)
            }
            Query::Me => false,
        }
    }
}

/// What `commit` may have changed.
///
/// Every resource an entry is filed under is treated as a possible task: a
/// query about an ID that is not a task matches nothing in the store.
pub fn affected(commit: &ChangeLogCommit) -> Affected {
    let mut affected = Affected::default();
    for entry in &commit.entries {
        let table = entry.table.as_str();
        affected.catalog |= CATALOG_TABLES.contains(&table);
        if !TASK_TABLES.contains(&table) {
            continue;
        }
        affected.lists = true;
        affected.open_changes |= table == "changes" || table == "tasks";
        affected
            .tasks
            .extend(entry.resources.iter().copied().map(TaskId));
    }
    affected
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use magentos_contracts::{
        ChangeKind, ChangeLogCommit, ChangeLogEntry, ChangeLogEntryId, ChangeLogPosition, TaskId,
    };
    use uuid::Uuid;

    use super::affected;
    use crate::core::query::{Query, Scope, TaskList};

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
    fn a_lease_change_refreshes_the_lists_and_its_task() {
        let task = TaskId(Uuid::new_v4());

        let affected = affected(&commit(&[("leases", vec![task.0])]));

        for query in [
            Query::Tasks(TaskList::default()),
            Query::Attention(Scope::default()),
            Query::Task(task),
            Query::Changes(task),
            Query::History(task),
            Query::Tags(task),
        ] {
            assert!(affected.touches(&query), "{query:?}");
        }
        assert!(!affected.touches(&Query::OpenChanges(Scope::default())));
        assert!(!affected.touches(&Query::Task(TaskId(Uuid::new_v4()))));
    }

    #[test]
    fn a_proposal_refreshes_the_open_changes() {
        let affected = affected(&commit(&[(
            "changes",
            vec![Uuid::new_v4(), Uuid::new_v4()],
        )]));

        assert!(affected.touches(&Query::OpenChanges(Scope::default())));
    }

    #[test]
    fn a_tag_change_refreshes_its_tasks_tags() {
        let task = Uuid::new_v4();

        let affected = affected(&commit(&[("resource_tags", vec![task])]));

        assert!(affected.touches(&Query::Tags(TaskId(task))));
    }

    #[test]
    fn a_new_repository_refreshes_the_scopes_and_users_refresh_nothing() {
        let affected = affected(&commit(&[("repositories", vec![Uuid::new_v4()])]));
        assert!(affected.touches(&Query::Repositories));
        assert!(!affected.lists);

        assert_eq!(
            super::affected(&commit(&[("users", vec![Uuid::new_v4()])])),
            Default::default()
        );
    }
}
