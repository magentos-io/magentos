//! The reads a screen can depend on, and how each is fetched.

use magentos_client::{ApiClient, ApiError, TaskFilter};
use magentos_contracts::{
    ChangeLogEntry, ChangeResponse, ListChangesQuery, MeResponse, ResourceKind, TagResponse,
    TaskDetailResponse, TaskId, TaskListItem,
};

/// Most tasks the console lists at once; the API caps a page at 200.
const TASK_PAGE: u32 = 200;
/// History entries shown for one task.
const HISTORY_PAGE: u32 = 50;
/// Change states that still wait on someone.
const OPEN_CHANGE_STATES: [&str; 3] = ["proposed", "validating", "validated"];

/// One read a screen depends on. Equal queries share one cached answer.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Query {
    /// The caller and its capabilities.
    Me,
    /// Every task, with its lease.
    Tasks,
    /// Changes that are still open, across tasks.
    OpenChanges,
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
    Tasks(Vec<TaskListItem>),
    OpenChanges(Vec<ChangeResponse>),
    Task(Box<TaskDetailResponse>),
    Changes(Vec<ChangeResponse>),
    History(Vec<ChangeLogEntry>),
    Tags(Vec<TagResponse>),
}

impl Query {
    /// The task this query is about, if it is about one.
    pub fn task(self) -> Option<TaskId> {
        match self {
            Self::Task(id) | Self::Changes(id) | Self::History(id) | Self::Tags(id) => Some(id),
            Self::Me | Self::Tasks | Self::OpenChanges => None,
        }
    }

    /// Reads the answer from the API.
    pub async fn fetch(self, api: &ApiClient) -> Result<Answer, ApiError> {
        Ok(match self {
            Self::Me => Answer::Me(api.me().await?),
            Self::Tasks => {
                let filter = TaskFilter {
                    limit: Some(TASK_PAGE),
                    ..TaskFilter::default()
                };
                Answer::Tasks(api.list_tasks(&filter).await?.tasks)
            }
            Self::OpenChanges => {
                let mut open = Vec::new();
                for status in OPEN_CHANGE_STATES {
                    let query = ListChangesQuery {
                        status: Some(status.to_owned()),
                        limit: Some(TASK_PAGE),
                        ..ListChangesQuery::default()
                    };
                    open.extend(api.find_changes(&query).await?.changes);
                }
                open.sort_by_key(|change| change.created_at);
                Answer::OpenChanges(open)
            }
            Self::Task(id) => Answer::Task(Box::new(api.get_task(id).await?)),
            Self::Changes(id) => Answer::Changes(api.list_changes(id).await?.changes),
            Self::History(id) => Answer::History(
                api.resource_history(ResourceKind::Task, id.0, HISTORY_PAGE)
                    .await?
                    .entries,
            ),
            Self::Tags(id) => Answer::Tags(api.list_tags(ResourceKind::Task, id.0).await?.tags),
        })
    }
}
