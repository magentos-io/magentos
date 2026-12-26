//! Which cached reads a committed transaction makes stale.

use std::collections::HashSet;

use magentos_contracts::{ActorKind, ChangeId, ChangeLogCommit, TaskId};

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
/// Tables the scope is chosen from, and the catalog shows.
const CATALOG_TABLES: [&str; 6] = [
    "organizations",
    "users",
    "groups",
    "projects",
    "repositories",
    "connections",
];
/// Tables the agents view shows.
const AGENT_TABLES: [&str; 2] = ["agents", "agent_tokens"];
/// Tables a change's integration is read from. Each files its rows under
/// the change and its task.
const INTEGRATION_TABLES: [&str; 4] = [
    "changes",
    "change_integrations",
    "change_checks",
    "change_reviews",
];

/// What one commit may have made stale.
#[derive(Debug, Default, PartialEq)]
pub struct Affected {
    /// Every task list, whatever its scope and filter.
    pub lists: bool,
    /// Every list of open changes.
    pub open_changes: bool,
    /// The projects and repositories.
    pub catalog: bool,
    /// The agents and their tokens.
    pub agents: bool,
    /// The log view: every commit adds to it.
    pub log: bool,
    /// The interventions report: the operator acted, or a change merged.
    pub report: bool,
    /// The dependency graph: an edge, or a task's state, changed.
    pub dependencies: bool,
    /// The tasks whose own reads are stale.
    pub tasks: HashSet<TaskId>,
    /// The changes whose integration is stale.
    pub changes: HashSet<ChangeId>,
}

impl Affected {
    /// Whether the answer of `query` may have changed.
    pub fn touches(&self, query: &Query) -> bool {
        match query {
            Query::Tasks(_) | Query::Attention(_) => self.lists,
            Query::OpenChanges(_) | Query::Queues(_) => self.open_changes,
            Query::Projects | Query::Repositories | Query::Catalog => self.catalog,
            // A move or delete preview depends on most tables; any commit
            // may change it.
            Query::MovePreview(_) | Query::Tree(..) | Query::Documents(_) | Query::Limits(_) => {
                self.log
            }
            Query::Task(id)
            | Query::Changes(id)
            | Query::History(id)
            | Query::Tags(id)
            | Query::Flow(id) => self.tasks.contains(id),
            Query::Agents(_) | Query::AgentTokens(_) => self.agents,
            Query::Report => self.report,
            // Analytics learns from the same events a moment later; a task
            // that changed is the likeliest moment its numbers moved.
            Query::Analytics(_) | Query::Alerts => self.lists,
            Query::Dependencies(_) => self.dependencies,
            // The worker gives up on a delivery without a commit, so any
            // commit is as good a moment as any.
            Query::Log | Query::DeadLetters => self.log,
            Query::Integration(id) => self.changes.contains(id),
            // A change's base and result never move.
            // The Git host's state, which the change log does not record.
            Query::Me | Query::Diff(_) | Query::Head(_) | Query::Issues(_) => false,
        }
    }
}

/// What `commit` may have changed.
///
/// Every resource an entry is filed under is treated as a possible task: a
/// query about an ID that is not a task matches nothing in the store.
pub fn affected(commit: &ChangeLogCommit) -> Affected {
    let mut affected = Affected {
        log: !commit.entries.is_empty(),
        ..Affected::default()
    };
    for entry in &commit.entries {
        let table = entry.table.as_str();
        affected.report |=
            entry.actor_kind == Some(ActorKind::Operator) || table == "change_integrations";
        affected.catalog |= CATALOG_TABLES.contains(&table);
        affected.dependencies |= matches!(table, "task_dependencies" | "tasks");
        affected.agents |= AGENT_TABLES.contains(&table);
        if INTEGRATION_TABLES.contains(&table) {
            affected
                .changes
                .extend(entry.resources.iter().copied().map(ChangeId));
            // The task's history shows its integration too.
            affected
                .tasks
                .extend(entry.resources.iter().copied().map(TaskId));
        }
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
        ChangeId, ChangeKind, ChangeLogCommit, ChangeLogEntry, ChangeLogEntryId, ChangeLogPosition,
        TaskId,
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
    fn an_observed_check_refreshes_its_changes_integration_but_not_the_lists() {
        let (change, task) = (Uuid::new_v4(), Uuid::new_v4());

        let affected = affected(&commit(&[("change_checks", vec![change, task])]));

        assert!(affected.touches(&Query::Integration(ChangeId(change))));
        assert!(affected.touches(&Query::History(TaskId(task))));
        assert!(!affected.touches(&Query::Diff(ChangeId(change))));
        assert!(!affected.lists);
    }

    #[test]
    fn a_tag_change_refreshes_its_tasks_tags() {
        let task = Uuid::new_v4();

        let affected = affected(&commit(&[("resource_tags", vec![task])]));

        assert!(affected.touches(&Query::Tags(TaskId(task))));
    }

    #[test]
    fn the_report_is_read_again_when_the_operator_acts_or_a_change_merges() {
        let agent = affected(&commit(&[("tasks", vec![Uuid::new_v4()])]));
        assert!(!agent.touches(&Query::Report));
        assert!(agent.touches(&Query::Queues(Scope::default())));

        let merged = affected(&commit(&[("change_integrations", vec![Uuid::new_v4()])]));
        assert!(merged.touches(&Query::Report));

        let mut released = commit(&[("leases", vec![Uuid::new_v4()])]);
        released.entries[0].actor_kind = Some(magentos_contracts::ActorKind::Operator);
        assert!(affected(&released).touches(&Query::Report));
    }

    #[test]
    fn the_graph_is_read_again_when_an_edge_or_a_task_changes() {
        let edge = affected(&commit(&[("task_dependencies", vec![Uuid::new_v4()])]));
        assert!(edge.touches(&Query::Dependencies(Scope::default())));
        let lease = affected(&commit(&[("leases", vec![Uuid::new_v4()])]));
        assert!(!lease.touches(&Query::Dependencies(Scope::default())));
    }

    #[test]
    fn a_new_repository_refreshes_the_scopes_and_users_only_the_catalog() {
        let affected = affected(&commit(&[("repositories", vec![Uuid::new_v4()])]));
        assert!(affected.touches(&Query::Repositories));
        assert!(affected.touches(&Query::Catalog));
        assert!(!affected.lists);

        let users = super::affected(&commit(&[("users", vec![Uuid::new_v4()])]));
        assert!(users.touches(&Query::Catalog));
        assert!(!users.lists && !users.agents && users.tasks.is_empty());
        assert!(users.touches(&Query::Log), "every commit shows in the log");
    }

    #[test]
    fn a_disabled_agent_refreshes_the_agents() {
        let affected = affected(&commit(&[("agents", vec![Uuid::new_v4()])]));

        assert!(affected.touches(&Query::Agents(Scope::default())));
        assert!(!affected.lists);
    }
}
