//! Task dependencies: a task waits for the tasks it depends on to complete
//! before an agent may claim it.

use serde::{Deserialize, Serialize};

use crate::{ProjectId, RepositoryId, TaskId, TaskResponse};

/// One task waiting on another.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskDependencyResponse {
    /// The task that waits.
    pub task_id: TaskId,
    /// The task it waits on, which must complete first.
    pub depends_on_task_id: TaskId,
}

/// Which dependencies to list: those of one project or repository, or all.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ListDependenciesQuery {
    /// Only the dependencies of this project's tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Only the dependencies of this repository's tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<RepositoryId>,
}

/// The dependencies in scope and every task they name, so a client can draw
/// the graph without reading each task.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListDependenciesResponse {
    pub dependencies: Vec<TaskDependencyResponse>,
    pub tasks: Vec<TaskResponse>,
}
