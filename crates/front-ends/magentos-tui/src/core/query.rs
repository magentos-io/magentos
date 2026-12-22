//! The reads a screen can depend on, and how each is fetched.

use magentos_client::{ApiClient, ApiError, TaskFilter};
use magentos_contracts::{
    AgentId, AgentResponse, AgentTokenResponse, AlertList, AnalyticsName, ChangeDiffResponse,
    ChangeId, ChangeIntegrationResponse, ChangeLogEntry, ChangeLogQuery, ChangeResponse,
    DeadLetterResponse, DocumentKind, DocumentResponse, EffectiveLimitsResponse, Filter, FilterOp,
    FlowRunResponse, InterventionReportQuery, InterventionReportResponse, ListChangesQuery,
    ListDependenciesQuery, ListDependenciesResponse, ListTrackerIssuesQuery, MeResponse,
    MetricQuery, MetricResult, MoveReport, ProjectId, ProjectOwner, ProjectResponse,
    RepositoryHeadResponse, RepositoryId, RepositoryResponse, ResourceKind, ResourceTreeResponse,
    ScopeRef, TagResponse, TaskDetailResponse, TaskId, TaskListItem, TimeGrain, TimeRange,
    TrackerIssue, TrackerState,
};
use uuid::Uuid;

use super::catalog::Catalog;

/// Tasks per request; the API caps a page at 200.
const PAGE: u32 = 200;
/// Most pages the task list loads, so a scrolled list stays cheap to reload.
pub const MAX_TASK_PAGES: u8 = 10;
/// Most pages read for each state that may need the operator.
const ATTENTION_PAGES: u8 = 10;
/// History entries shown for one task.
const HISTORY_PAGE: u32 = 50;
/// Entries the log view shows.
const LOG_PAGE: u32 = 200;
/// Open issues read to import from; trackers cap a page at 100.
const ISSUE_PAGE: u32 = 100;
/// Days the analytics view reads.
pub const ANALYTICS_DAYS: i64 = 7;
/// The metrics the analytics view shows, one column each.
pub const ANALYTICS_METRICS: [&str; 4] = [
    "attempt.ended",
    "attempt.success_rate",
    "attempt.duration_p50",
    "usage.cost",
];
/// Change states that still wait on someone.
const OPEN_CHANGE_STATES: [&str; 3] = ["proposed", "validating", "validated"];
/// Task states in which a task may need the operator: leased ones whose
/// lease may have run out, and those that stopped.
const ATTENTION_STATES: [&str; 4] = ["claimed", "running", "failed", "blocked"];

/// The part of the system the console shows: everything, one project, or one
/// repository.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Scope {
    pub project: Option<ProjectId>,
    pub repository: Option<RepositoryId>,
}

/// The task list as the operator narrowed it, and how far it is scrolled.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct TaskList {
    pub scope: Scope,
    /// Only tasks in this state.
    pub status: Option<String>,
    /// Only tasks with this `key` or `key=value` tag.
    pub tag: Option<String>,
    /// How many pages are loaded, from 1 to [`MAX_TASK_PAGES`].
    pub pages: u8,
}

/// One read a screen depends on. Equal queries share one cached answer.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Query {
    /// The caller and its capabilities.
    Me,
    /// Every project, to choose a scope from.
    Projects,
    /// Every repository, to choose a scope from.
    Repositories,
    /// The task list.
    Tasks(TaskList),
    /// Tasks in scope that may need the operator, whatever the list shows.
    Attention(Scope),
    /// Changes in scope that are still open.
    OpenChanges(Scope),
    /// One task with its repository and lease.
    Task(TaskId),
    /// Every change proposed for one task.
    Changes(TaskId),
    /// One task's recent history, newest first.
    History(TaskId),
    /// One task's tags, by key.
    Tags(TaskId),
    /// The agents of the projects in scope, oldest first.
    Agents(Scope),
    /// One agent's tokens, without their secrets.
    AgentTokens(AgentId),
    /// The latest change log entries, newest first.
    Log,
    /// Where one change's integration stands.
    Integration(ChangeId),
    /// What one change does to its base, as its Git host compares them.
    Diff(ChangeId),
    /// How often the operator stepped in over the last two weeks.
    Report,
    /// The deliveries the worker gave up on.
    DeadLetters,
    /// The last days' metrics in scope, by day, from the analytics service.
    Analytics(Scope),
    /// The alert rules the operator may see, and where each stands.
    Alerts,
    /// Where a repository's default ref points on its Git host now.
    Head(RepositoryId),
    /// A repository's head and the open issues of its tracker.
    Issues(RepositoryId),
    /// The open changes of each repository in scope.
    Queues(Scope),
    /// Which tasks in scope wait on which.
    Dependencies(Scope),
    /// Every organisation, user, group, project, repository, and
    /// connection.
    Catalog,
    /// What a move would detach, or what blocks it.
    MovePreview(PlannedMove),
    /// A resource and everything it owns, which a forced delete takes.
    Tree(ResourceKind, Uuid),
    /// The documents of every kind that one scope holds.
    Documents(ScopeRef),
    /// The flow run of one task, if it has one.
    Flow(TaskId),
    /// The limits in force at one repository.
    Limits(RepositoryId),
}

/// A move whose consequences are read before it is confirmed.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum PlannedMove {
    Project(ProjectId, ProjectOwner),
    Repository(RepositoryId, ProjectId),
}

/// What a [`Query`] returned.
#[derive(Debug)]
pub enum Answer {
    Me(MeResponse),
    Projects(Vec<ProjectResponse>),
    Repositories(Vec<RepositoryResponse>),
    Tasks(TaskPages),
    Attention(Vec<TaskListItem>),
    OpenChanges(Vec<ChangeResponse>),
    Task(Box<TaskDetailResponse>),
    Changes(Vec<ChangeResponse>),
    History(Vec<ChangeLogEntry>),
    Tags(Vec<TagResponse>),
    Agents(Vec<AgentResponse>),
    AgentTokens(Vec<AgentTokenResponse>),
    Log(Vec<ChangeLogEntry>),
    Integration(Box<ChangeIntegrationResponse>),
    Diff(Box<ChangeDiffResponse>),
    Report(Box<InterventionReportResponse>),
    DeadLetters(Vec<DeadLetterResponse>),
    Analytics(Box<MetricResult>),
    Alerts(Box<AlertList>),
    Head(Box<RepositoryHeadResponse>),
    Issues(Box<RepositoryIssues>),
    Queues(Vec<RepositoryQueue>),
    Dependencies(Box<ListDependenciesResponse>),
    Catalog(Box<Catalog>),
    MovePreview(MoveReport),
    Tree(Box<ResourceTreeResponse>),
    Documents(Vec<DocumentResponse>),
    Flow(Option<Box<FlowRunResponse>>),
    Limits(Box<EffectiveLimitsResponse>),
}

/// One repository and its open changes, oldest first.
#[derive(Debug)]
pub struct RepositoryQueue {
    pub repository: RepositoryResponse,
    pub changes: Vec<ChangeResponse>,
}

/// The open issues of a repository's tracker, with the head a task made of
/// one starts from.
#[derive(Debug)]
pub struct RepositoryIssues {
    pub head: RepositoryHeadResponse,
    /// Newest first, as the tracker lists them.
    pub issues: Vec<TrackerIssue>,
    /// Whether the tracker has more open issues than were read.
    pub more: bool,
}

/// The loaded pages of the task list.
#[derive(Debug, Default)]
pub struct TaskPages {
    pub tasks: Vec<TaskListItem>,
    /// Whether more tasks follow the loaded pages.
    pub more: bool,
}

impl Scope {
    fn filter(self) -> TaskFilter {
        TaskFilter {
            project_id: self.project,
            repository_id: self.repository,
            limit: Some(PAGE),
            ..TaskFilter::default()
        }
    }
}

impl Query {
    /// The task this query is about, if it is about one.
    pub fn task(&self) -> Option<TaskId> {
        match self {
            Self::Task(id)
            | Self::Changes(id)
            | Self::History(id)
            | Self::Tags(id)
            | Self::Flow(id) => Some(*id),
            Self::Me
            | Self::Projects
            | Self::Repositories
            | Self::Tasks(_)
            | Self::Attention(_)
            | Self::OpenChanges(_)
            | Self::Agents(_)
            | Self::AgentTokens(_)
            | Self::Log
            | Self::Integration(_)
            | Self::Diff(_)
            | Self::Report
            | Self::DeadLetters
            | Self::Analytics(_)
            | Self::Alerts
            | Self::Head(_)
            | Self::Issues(_)
            | Self::Queues(_)
            | Self::Dependencies(_)
            | Self::Catalog
            | Self::MovePreview(_)
            | Self::Tree(..)
            | Self::Documents(_)
            | Self::Limits(_) => None,
        }
    }

    /// Reads the answer from the API.
    pub async fn fetch(&self, api: &ApiClient) -> Result<Answer, ApiError> {
        Ok(match self {
            Self::Me => Answer::Me(api.me().await?),
            Self::Projects => Answer::Projects(api.list_projects(PAGE).await?.projects),
            Self::Repositories => {
                Answer::Repositories(api.list_repositories(PAGE).await?.repositories)
            }
            Self::Tasks(list) => {
                let filter = TaskFilter {
                    status: list.status.clone(),
                    tag: list.tag.clone(),
                    ..list.scope.filter()
                };
                let (tasks, more) = pages(api, filter, list.pages.max(1)).await?;
                Answer::Tasks(TaskPages { tasks, more })
            }
            Self::Attention(scope) => {
                let mut tasks = Vec::new();
                for status in ATTENTION_STATES {
                    let filter = TaskFilter {
                        status: Some(status.to_owned()),
                        ..scope.filter()
                    };
                    tasks.extend(pages(api, filter, ATTENTION_PAGES).await?.0);
                }
                Answer::Attention(tasks)
            }
            Self::OpenChanges(scope) => {
                Answer::OpenChanges(open_changes(api, scope.project, scope.repository).await?)
            }
            Self::Queues(scope) => {
                let mut queues = Vec::new();
                for repository in api.list_repositories(PAGE).await?.repositories {
                    let wanted = scope.repository.is_none_or(|id| id == repository.id)
                        && scope.project.is_none_or(|id| id == repository.project_id);
                    if !wanted {
                        continue;
                    }
                    let changes = open_changes(api, None, Some(repository.id)).await?;
                    queues.push(RepositoryQueue {
                        repository,
                        changes,
                    });
                }
                Answer::Queues(queues)
            }
            Self::Dependencies(scope) => {
                let query = ListDependenciesQuery {
                    project_id: scope.project,
                    repository_id: scope.repository,
                };
                Answer::Dependencies(Box::new(api.list_dependencies(&query).await?))
            }
            Self::Catalog => Answer::Catalog(Box::new(Catalog {
                organizations: api.list_organizations(PAGE).await?.organizations,
                users: api.list_users(PAGE).await?.users,
                groups: api.list_groups(PAGE).await?.groups,
                projects: api.list_projects(PAGE).await?.projects,
                repositories: api.list_repositories(PAGE).await?.repositories,
                connections: api.list_connections(PAGE).await?.connections,
            })),
            Self::MovePreview(PlannedMove::Project(project, owner)) => {
                Answer::MovePreview(api.preview_project_move(*project, owner).await?)
            }
            Self::MovePreview(PlannedMove::Repository(repository, project)) => {
                Answer::MovePreview(api.preview_repository_move(*repository, *project).await?)
            }
            Self::Tree(resource, id) => {
                Answer::Tree(Box::new(api.resource_tree(*resource, *id).await?))
            }
            Self::Documents(scope) => {
                let mut documents = Vec::new();
                for kind in DocumentKind::ALL {
                    // A person's preferences are theirs: the list is of the
                    // scope's own documents only.
                    documents.extend(api.list_documents(kind, *scope).await?);
                }
                Answer::Documents(documents)
            }
            Self::Limits(id) => Answer::Limits(Box::new(api.effective_limits(*id).await?)),
            Self::Flow(id) => match api.get_flow_run(*id).await {
                Ok(run) => Answer::Flow(Some(Box::new(run))),
                // A task without a flow has no run to show.
                Err(error) if error.http_status == Some(404) => Answer::Flow(None),
                Err(error) => return Err(error),
            },
            Self::Task(id) => Answer::Task(Box::new(api.get_task(*id).await?)),
            Self::Changes(id) => Answer::Changes(api.list_changes(*id).await?.changes),
            Self::History(id) => Answer::History(
                api.resource_history(ResourceKind::Task, id.0, HISTORY_PAGE)
                    .await?
                    .entries,
            ),
            Self::Tags(id) => Answer::Tags(api.list_tags(ResourceKind::Task, id.0).await?.tags),
            Self::Agents(scope) => {
                // Agents belong to projects; without one, read every project's.
                let projects = match scope.project {
                    Some(project) => vec![project],
                    None => api
                        .list_projects(PAGE)
                        .await?
                        .projects
                        .into_iter()
                        .map(|project| project.id)
                        .collect(),
                };
                let mut agents = Vec::new();
                for project in projects {
                    agents.extend(api.list_agents(project).await?.agents);
                }
                Answer::Agents(agents)
            }
            Self::AgentTokens(id) => Answer::AgentTokens(api.list_agent_tokens(*id).await?.tokens),
            Self::Log => {
                let query = ChangeLogQuery {
                    limit: Some(LOG_PAGE),
                    ..ChangeLogQuery::default()
                };
                Answer::Log(api.list_logs(&query).await?.entries)
            }
            Self::Integration(id) => {
                Answer::Integration(Box::new(api.get_change_integration(*id).await?))
            }
            Self::Diff(id) => Answer::Diff(Box::new(api.get_change_diff(*id).await?)),
            Self::Report => Answer::Report(Box::new(
                api.intervention_report(&InterventionReportQuery::default())
                    .await?,
            )),
            Self::DeadLetters => Answer::DeadLetters(api.list_dead_letters().await?.dead_letters),
            Self::Analytics(scope) => Answer::Analytics(Box::new(
                api.analytics_query(&analytics_query(scope)).await?,
            )),
            Self::Alerts => Answer::Alerts(Box::new(api.analytics_alerts().await?)),
            Self::Head(id) => Answer::Head(Box::new(api.repository_head(*id).await?)),
            Self::Issues(id) => {
                let head = api.repository_head(*id).await?;
                let query = ListTrackerIssuesQuery {
                    target: head.target.clone(),
                    state: Some(TrackerState::Open),
                    limit: Some(ISSUE_PAGE),
                    cursor: None,
                };
                let page = api.list_issues(head.connection_id, &query).await?;
                Answer::Issues(Box::new(RepositoryIssues {
                    head,
                    issues: page.items,
                    more: page.next_cursor.is_some(),
                }))
            }
        })
    }
}

/// The changes still open in a project or repository, oldest first.
async fn open_changes(
    api: &ApiClient,
    project_id: Option<ProjectId>,
    repository_id: Option<RepositoryId>,
) -> Result<Vec<ChangeResponse>, ApiError> {
    let mut open = Vec::new();
    for status in OPEN_CHANGE_STATES {
        let query = ListChangesQuery {
            project_id,
            repository_id,
            status: Some(status.to_owned()),
            limit: Some(PAGE),
            ..ListChangesQuery::default()
        };
        open.extend(api.find_changes(&query).await?.changes);
    }
    open.sort_by_key(|change| change.created_at);
    Ok(open)
}

/// Reads up to `pages` pages of tasks, and whether more follow.
async fn pages(
    api: &ApiClient,
    filter: TaskFilter,
    pages: u8,
) -> Result<(Vec<TaskListItem>, bool), ApiError> {
    let mut tasks = Vec::new();
    let mut after = None;
    for _ in 0..pages {
        let page = api
            .list_tasks(&TaskFilter {
                after: after.take(),
                ..filter.clone()
            })
            .await?;
        tasks.extend(page.tasks);
        match page.next_after {
            Some(next) => after = Some(next),
            None => return Ok((tasks, false)),
        }
    }
    Ok((tasks, true))
}

/// The analytics view's query: its metrics by day over the last
/// [`ANALYTICS_DAYS`] to the next hour, narrowed to the scope.
pub fn analytics_query(scope: &Scope) -> MetricQuery {
    use chrono::{Duration, DurationRound, Utc};
    let to = Utc::now()
        .duration_trunc(Duration::hours(1))
        .map_or_else(|_| Utc::now(), |hour| hour + Duration::hours(1));
    let mut filters = Vec::new();
    let narrowed = [
        ("repository", scope.repository.map(|id| id.0)),
        ("project", scope.project.map(|id| id.0)),
    ];
    if let Some((dimension, id)) = narrowed
        .into_iter()
        .find_map(|(name, id)| id.map(|id| (name, id)))
    {
        filters.push(Filter {
            dimension: AnalyticsName::new(dimension.to_owned()).expect("a known dimension"),
            op: FilterOp::Eq,
            values: vec![id.to_string()],
        });
    }
    MetricQuery {
        metrics: ANALYTICS_METRICS
            .iter()
            .map(|name| AnalyticsName::new((*name).to_owned()).expect("a known metric"))
            .collect(),
        group_by: Vec::new(),
        filters,
        time: TimeRange {
            from: to - Duration::days(ANALYTICS_DAYS),
            to,
            grain: Some(TimeGrain::Day),
        },
        limit: None,
    }
}
