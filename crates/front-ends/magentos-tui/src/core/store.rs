//! The console's only copy of API data, kept per [`Query`].
//!
//! Screens never fetch: they say which queries they need, and the store asks
//! for those it lacks or holds stale. A generation number tags every request,
//! so an answer that arrives after a newer request was sent is dropped.

use std::collections::{HashMap, HashSet};

use magentos_client::ApiError;
use magentos_contracts::{
    AgentId, AgentResponse, AgentTokenResponse, AlertList, ChangeDiffResponse, ChangeId,
    ChangeIntegrationResponse, ChangeLogEntry, ChangeResponse, DeadLetterResponse,
    DocumentResponse, EffectiveLimitsResponse, FlowRunResponse, InterventionReportResponse,
    ListDependenciesResponse, MeResponse, MetricResult, MoveReport, ProjectResponse,
    RepositoryHeadResponse, RepositoryId, RepositoryResponse, ResourceKind, ResourceTreeNode,
    ScopeRef, TagResponse, TaskDetailResponse, TaskId, TaskListItem,
};
use uuid::Uuid;

use super::{
    catalog::Catalog,
    query::{
        Answer, PlannedMove, Query, RepositoryIssues, RepositoryQueue, Scope, TaskList, TaskPages,
    },
};

/// How far one query got.
#[derive(Debug)]
pub enum Load {
    /// Requested, with no answer yet.
    Loading,
    /// Answered; `Answer` holds the data.
    Ready,
    /// The last request failed; any earlier answer is kept.
    Failed(ApiError),
}

#[derive(Debug)]
struct Entry {
    load: Load,
    answer: Option<Answer>,
    /// Generation of the request in flight or last sent.
    generation: u64,
    /// Whether the answer may be out of date and must be read again.
    stale: bool,
}

/// A request the store wants sent: read `query`, tagged `generation`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fetch {
    pub query: Query,
    pub generation: u64,
}

/// Cached answers by query.
#[derive(Debug, Default)]
pub struct Store {
    entries: HashMap<Query, Entry>,
    next_generation: u64,
}

impl Store {
    /// Requests every query in `wanted` that has no answer or a stale one and
    /// none in flight, and forgets the queries no screen wants any more.
    pub fn want(&mut self, wanted: &HashSet<Query>) -> Vec<Fetch> {
        self.entries.retain(|query, _| wanted.contains(query));
        let mut fetches = Vec::new();
        for query in wanted {
            let generation = self.next_generation + 1;
            let entry = self.entries.entry(query.clone()).or_insert(Entry {
                load: Load::Loading,
                answer: None,
                generation: 0,
                stale: true,
            });
            let in_flight = matches!(entry.load, Load::Loading) && entry.generation != 0;
            if entry.stale && !in_flight {
                self.next_generation = generation;
                entry.generation = generation;
                entry.load = Load::Loading;
                entry.stale = false;
                fetches.push(Fetch {
                    query: query.clone(),
                    generation,
                });
            }
        }
        fetches
    }

    /// Records an answer, unless a newer request for the same query was sent
    /// meanwhile. Returns whether it was recorded.
    pub fn answer(&mut self, fetch: Fetch, result: Result<Answer, ApiError>) -> bool {
        let Some(entry) = self.entries.get_mut(&fetch.query) else {
            return false;
        };
        if entry.generation != fetch.generation {
            return false;
        }
        match result {
            Ok(answer) => {
                entry.answer = Some(answer);
                entry.load = Load::Ready;
            }
            Err(error) => entry.load = Load::Failed(error),
        }
        true
    }

    /// Marks queries out of date; the next [`Store::want`] reads them again.
    /// A query in flight is read again once it answers, because its answer
    /// may predate the change.
    pub fn invalidate(&mut self, queries: impl IntoIterator<Item = Query>) {
        let queries: Vec<Query> = queries.into_iter().collect();
        self.invalidate_where(|query| queries.contains(query));
    }

    /// Marks every query `stale` holds for out of date.
    pub fn invalidate_where(&mut self, stale: impl Fn(&Query) -> bool) {
        for (query, entry) in &mut self.entries {
            if !stale(query) {
                continue;
            }
            entry.stale = true;
            if matches!(entry.load, Load::Loading) {
                // Drop the answer in flight and ask again.
                entry.load = Load::Ready;
            }
        }
    }

    /// Marks every query out of date, such as after the stream reconnects.
    pub fn invalidate_all(&mut self) {
        self.invalidate_where(|_| true);
    }

    /// How far `query` got, if any screen wants it.
    pub fn load(&self, query: &Query) -> Option<&Load> {
        self.entries.get(query).map(|entry| &entry.load)
    }

    /// Whether `query` has never answered and is being read.
    pub fn is_loading(&self, query: &Query) -> bool {
        self.entries
            .get(query)
            .is_some_and(|entry| entry.answer.is_none() && matches!(entry.load, Load::Loading))
    }

    /// The last error of `query`, if its last request failed.
    pub fn error(&self, query: &Query) -> Option<&ApiError> {
        match self.load(query)? {
            Load::Failed(error) => Some(error),
            Load::Loading | Load::Ready => None,
        }
    }

    fn answer_of(&self, query: &Query) -> Option<&Answer> {
        self.entries.get(query)?.answer.as_ref()
    }

    /// The caller, once `GET /v1/me` answered.
    pub fn me(&self) -> Option<&MeResponse> {
        match self.answer_of(&Query::Me)? {
            Answer::Me(me) => Some(me),
            _ => None,
        }
    }

    /// Every project, once read.
    pub fn projects(&self) -> &[ProjectResponse] {
        match self.answer_of(&Query::Projects) {
            Some(Answer::Projects(projects)) => projects,
            _ => &[],
        }
    }

    /// Every repository, once read.
    pub fn repositories(&self) -> &[RepositoryResponse] {
        match self.answer_of(&Query::Repositories) {
            Some(Answer::Repositories(repositories)) => repositories,
            _ => &[],
        }
    }

    /// The loaded pages of a task list, once it answered.
    pub fn task_list(&self, list: &TaskList) -> Option<&TaskPages> {
        match self.answer_of(&Query::Tasks(list.clone()))? {
            Answer::Tasks(pages) => Some(pages),
            _ => None,
        }
    }

    /// Tasks in `scope` that may need the operator.
    pub fn attention(&self, scope: Scope) -> &[TaskListItem] {
        match self.answer_of(&Query::Attention(scope)) {
            Some(Answer::Attention(tasks)) => tasks,
            _ => &[],
        }
    }

    /// Changes in `scope` that are still open, oldest first.
    pub fn open_changes(&self, scope: Scope) -> &[ChangeResponse] {
        match self.answer_of(&Query::OpenChanges(scope)) {
            Some(Answer::OpenChanges(changes)) => changes,
            _ => &[],
        }
    }

    /// One task in detail.
    pub fn task(&self, id: TaskId) -> Option<&TaskDetailResponse> {
        match self.answer_of(&Query::Task(id))? {
            Answer::Task(task) => Some(task),
            _ => None,
        }
    }

    /// Every change of one task, oldest first.
    pub fn changes(&self, id: TaskId) -> &[ChangeResponse] {
        match self.answer_of(&Query::Changes(id)) {
            Some(Answer::Changes(changes)) => changes,
            _ => &[],
        }
    }

    /// One task's recent history, newest first.
    pub fn history(&self, id: TaskId) -> &[ChangeLogEntry] {
        match self.answer_of(&Query::History(id)) {
            Some(Answer::History(entries)) => entries,
            _ => &[],
        }
    }

    /// One task's tags, by key.
    pub fn tags(&self, id: TaskId) -> &[TagResponse] {
        match self.answer_of(&Query::Tags(id)) {
            Some(Answer::Tags(tags)) => tags,
            _ => &[],
        }
    }

    /// The agents of the projects in `scope`, once read.
    pub fn agents(&self, scope: Scope) -> &[AgentResponse] {
        match self.answer_of(&Query::Agents(scope)) {
            Some(Answer::Agents(agents)) => agents,
            _ => &[],
        }
    }

    /// One agent's tokens, once read.
    pub fn agent_tokens(&self, id: AgentId) -> &[AgentTokenResponse] {
        match self.answer_of(&Query::AgentTokens(id)) {
            Some(Answer::AgentTokens(tokens)) => tokens,
            _ => &[],
        }
    }

    /// The latest change log entries, newest first.
    pub fn log(&self) -> &[ChangeLogEntry] {
        match self.answer_of(&Query::Log) {
            Some(Answer::Log(entries)) => entries,
            _ => &[],
        }
    }

    /// Where one change's integration stands, once read.
    pub fn integration(&self, id: ChangeId) -> Option<&ChangeIntegrationResponse> {
        match self.answer_of(&Query::Integration(id))? {
            Answer::Integration(integration) => Some(integration),
            _ => None,
        }
    }

    /// One change's diff, once its Git host answered.
    pub fn diff(&self, id: ChangeId) -> Option<&ChangeDiffResponse> {
        match self.answer_of(&Query::Diff(id))? {
            Answer::Diff(diff) => Some(diff),
            _ => None,
        }
    }

    /// Where a repository's default ref pointed when last read, by itself
    /// or with its issues.
    pub fn head(&self, repository: RepositoryId) -> Option<&RepositoryHeadResponse> {
        match self.answer_of(&Query::Head(repository)) {
            Some(Answer::Head(head)) => Some(head),
            _ => self.issues(repository).map(|issues| &issues.head),
        }
    }

    /// The open issues of a repository's tracker, once read.
    pub fn issues(&self, repository: RepositoryId) -> Option<&RepositoryIssues> {
        match self.answer_of(&Query::Issues(repository))? {
            Answer::Issues(issues) => Some(issues),
            _ => None,
        }
    }

    /// Which tasks in `scope` wait on which, once read.
    pub fn dependencies(&self, scope: Scope) -> Option<&ListDependenciesResponse> {
        match self.answer_of(&Query::Dependencies(scope))? {
            Answer::Dependencies(graph) => Some(graph),
            _ => None,
        }
    }

    /// The open changes of each repository in `scope`.
    pub fn queues(&self, scope: Scope) -> &[RepositoryQueue] {
        match self.answer_of(&Query::Queues(scope)) {
            Some(Answer::Queues(queues)) => queues,
            _ => &[],
        }
    }

    /// The catalog, once read.
    pub fn catalog(&self) -> Option<&Catalog> {
        match self.answer_of(&Query::Catalog)? {
            Answer::Catalog(catalog) => Some(catalog),
            _ => None,
        }
    }

    /// What `planned` would detach or be blocked by, once read.
    pub fn move_preview(&self, planned: &PlannedMove) -> Option<&MoveReport> {
        match self.answer_of(&Query::MovePreview(planned.clone()))? {
            Answer::MovePreview(report) => Some(report),
            _ => None,
        }
    }

    /// The flow run of a task, once read; `None` while unread or when the task
    /// has no flow.
    pub fn flow(&self, task: TaskId) -> Option<&FlowRunResponse> {
        match self.answer_of(&Query::Flow(task))? {
            Answer::Flow(run) => run.as_deref(),
            _ => None,
        }
    }

    /// The limits in force at a repository, once read.
    pub fn limits(&self, repository: RepositoryId) -> Option<&EffectiveLimitsResponse> {
        match self.answer_of(&Query::Limits(repository))? {
            Answer::Limits(limits) => Some(limits),
            _ => None,
        }
    }

    /// The documents `scope` holds, of every kind, once read.
    pub fn documents(&self, scope: ScopeRef) -> &[DocumentResponse] {
        match self.answer_of(&Query::Documents(scope)) {
            Some(Answer::Documents(documents)) => documents,
            _ => &[],
        }
    }

    /// A resource and what it owns, once read.
    pub fn tree(&self, resource: ResourceKind, id: Uuid) -> Option<&ResourceTreeNode> {
        match self.answer_of(&Query::Tree(resource, id))? {
            Answer::Tree(tree) => Some(&tree.root),
            _ => None,
        }
    }

    /// The analytics view's metrics in `scope`, once read.
    pub fn analytics(&self, scope: Scope) -> Option<&MetricResult> {
        match self.answer_of(&Query::Analytics(scope))? {
            Answer::Analytics(result) => Some(result),
            _ => None,
        }
    }

    /// The alert rules, once read.
    pub fn alerts(&self) -> Option<&AlertList> {
        match self.answer_of(&Query::Alerts)? {
            Answer::Alerts(alerts) => Some(alerts),
            _ => None,
        }
    }

    /// The interventions report, once read.
    pub fn report(&self) -> Option<&InterventionReportResponse> {
        match self.answer_of(&Query::Report)? {
            Answer::Report(report) => Some(report),
            _ => None,
        }
    }

    /// The deliveries the worker gave up on, newest first.
    pub fn dead_letters(&self) -> &[DeadLetterResponse] {
        match self.answer_of(&Query::DeadLetters) {
            Some(Answer::DeadLetters(dead_letters)) => dead_letters,
            _ => &[],
        }
    }

    /// Answers a query directly, as if the API had, for tests and demos.
    #[cfg(test)]
    pub fn seed(&mut self, query: Query, answer: Answer) {
        self.entries.insert(
            query,
            Entry {
                load: Load::Ready,
                answer: Some(answer),
                generation: 0,
                stale: false,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use magentos_client::ApiError;
    use magentos_contracts::TaskId;
    use uuid::Uuid;

    use super::Store;
    use crate::core::query::{Answer, Query, Scope, TaskList, TaskPages};

    fn wanted(queries: &[Query]) -> HashSet<Query> {
        queries.iter().cloned().collect()
    }

    fn tasks() -> Query {
        Query::Tasks(TaskList::default())
    }

    fn empty() -> Answer {
        Answer::Tasks(TaskPages::default())
    }

    #[test]
    fn a_wanted_query_is_fetched_once_until_it_answers() {
        let mut store = Store::default();
        let want = wanted(&[tasks()]);

        let first = store.want(&want);
        assert_eq!(first.len(), 1);
        assert!(store.want(&want).is_empty(), "already in flight");
        assert!(store.is_loading(&tasks()));

        assert!(store.answer(first[0].clone(), Ok(empty())));
        assert!(store.want(&want).is_empty(), "fresh");
        assert!(!store.is_loading(&tasks()));
    }

    #[test]
    fn an_answer_older_than_the_last_request_is_dropped() {
        let mut store = Store::default();
        let want = wanted(&[tasks()]);
        let old = store.want(&want).remove(0);

        store.invalidate([tasks()]);
        let new = store.want(&want).remove(0);
        assert_ne!(old.generation, new.generation);

        assert!(!store.answer(old, Ok(empty())));
        assert!(store.answer(new, Ok(empty())));
    }

    #[test]
    fn an_invalidated_query_is_read_again_and_a_failure_keeps_the_data() {
        let mut store = Store::default();
        let open = Query::OpenChanges(Scope::default());
        let want = wanted(std::slice::from_ref(&open));
        let fetch = store.want(&want).remove(0);
        store.answer(fetch, Ok(Answer::OpenChanges(Vec::new())));

        store.invalidate_all();
        let mut again = store.want(&want);
        assert_eq!(again.len(), 1);
        store.answer(again.remove(0), Err(ApiError::validation("boom")));

        assert_eq!(store.error(&open).unwrap().message, "boom");
        assert!(store.open_changes(Scope::default()).is_empty());
        assert!(store.want(&want).is_empty(), "a failure waits for a cue");
    }

    #[test]
    fn only_the_queries_a_predicate_names_are_invalidated() {
        let mut store = Store::default();
        let task = Query::Task(TaskId(Uuid::new_v4()));
        let want = wanted(&[tasks(), task.clone()]);
        for fetch in store.want(&want) {
            store.answer(fetch, Ok(empty()));
        }

        store.invalidate_where(|query| matches!(query, Query::Tasks(_)));

        let again = store.want(&want);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].query, tasks());
    }

    #[test]
    fn queries_no_screen_wants_are_forgotten() {
        let mut store = Store::default();
        let task = Query::Task(TaskId(Uuid::new_v4()));
        let fetch = store.want(&wanted(std::slice::from_ref(&task))).remove(0);

        store.want(&wanted(&[tasks()]));

        assert!(store.load(&task).is_none());
        assert!(!store.answer(fetch, Ok(empty())));
    }
}
