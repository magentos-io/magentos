//! `GET /v1/tasks` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListTasksQuery, ListTasksResponse, TaskCursor, validate_list_limit};
use magentos_domain::TaskStatus;
use magentos_storage::TaskListFilter;

use crate::{auth::Caller, error::ApiError, routes::v1::tags::selector, state::AppState};

/// Lists tasks, oldest first, filtered by project, repository, lifecycle
/// state, and tag, one page at a time. An agent sees only its own project's
/// tasks.
pub(crate) async fn handler(
    State(state): State<AppState>,
    caller: Caller,
    query: Result<Query<ListTasksQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    let status = query
        .status
        .as_deref()
        .map(TaskStatus::parse)
        .transpose()
        .map_err(ApiError::validation)?;
    let filter = TaskListFilter {
        project_id: query.project_id,
        repository_id: query.repository_id,
        status,
        kind: query.kind,
        parent: query.parent,
        tag: selector(query.tag.as_deref())?,
        after: query
            .after
            .as_deref()
            .map(TaskCursor::parse)
            .transpose()
            .map_err(ApiError::validation)?,
        limit: query.limit,
    };
    let page = state
        .store
        .list_tasks(caller.project_scope(), &filter)
        .await?;
    Ok(Json(ListTasksResponse {
        tasks: page.tasks,
        next_after: page.next.map(|cursor| cursor.encode()),
    }))
}
