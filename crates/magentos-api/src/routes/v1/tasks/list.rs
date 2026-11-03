//! `GET /v1/tasks` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListTasksQuery, ListTasksResponse, validate_list_limit};
use magentos_domain::TaskStatus;

use crate::{error::ApiError, routes::v1::tags::selector, state::AppState};

/// Lists tasks, oldest first, filtered by repository, lifecycle state, and tag.
pub(crate) async fn handler(
    State(state): State<AppState>,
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
    let tag = selector(query.tag.as_deref())?;
    let tasks = state
        .store
        .list_tasks(query.repository_id, status, tag.as_ref(), query.limit)
        .await?;
    Ok(Json(ListTasksResponse { tasks }))
}
