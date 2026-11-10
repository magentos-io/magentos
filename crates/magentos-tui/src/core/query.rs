//! The reads a screen can depend on, and how each is fetched.

use magentos_client::{ApiClient, ApiError, TaskFilter};
use magentos_contracts::{
    ChangeLogEntry, ChangeResponse, ListChangesQuery, MeResponse, ProjectId, ProjectResponse,
    RepositoryId, RepositoryResponse, ResourceKind, TagResponse, TaskDetailResponse, TaskId,
    TaskListItem,
};

/// Tasks per request; the API caps a page at 200.
const PAGE: u32 = 200;
/// Most pages the task list loads, so a scrolled list stays cheap to reload.
pub const MAX_TASK_PAGES: u8 = 10;
/// Most pages read for each state that may need the operator.
const ATTENTION_PAGES: u8 = 10;
/// History entries shown for one task.
const HISTORY_PAGE: u32 = 50;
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
            Self::Task(id) | Self::Changes(id) | Self::History(id) | Self::Tags(id) => Some(*id),
            Self::Me
            | Self::Projects
            | Self::Repositories
            | Self::Tasks(_)
            | Self::Attention(_)
            | Self::OpenChanges(_) => None,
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
                let mut open = Vec::new();
                for status in OPEN_CHANGE_STATES {
                    let query = ListChangesQuery {
                        project_id: scope.project,
                        repository_id: scope.repository,
                        status: Some(status.to_owned()),
                        limit: Some(PAGE),
                        ..ListChangesQuery::default()
                    };
                    open.extend(api.find_changes(&query).await?.changes);
                }
                open.sort_by_key(|change| change.created_at);
                Answer::OpenChanges(open)
            }
            Self::Task(id) => Answer::Task(Box::new(api.get_task(*id).await?)),
            Self::Changes(id) => Answer::Changes(api.list_changes(*id).await?.changes),
            Self::History(id) => Answer::History(
                api.resource_history(ResourceKind::Task, id.0, HISTORY_PAGE)
                    .await?
                    .entries,
            ),
            Self::Tags(id) => Answer::Tags(api.list_tags(ResourceKind::Task, id.0).await?.tags),
        })
    }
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
