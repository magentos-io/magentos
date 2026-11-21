//! `GET /v1/changes` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListChangesQuery, ListChangesResponse, validate_list_limit};
use magentos_domain::ChangeStatus;
use magentos_storage::ChangeFilter;

use crate::{auth::Caller, error::ApiError, state::AppState};

/// Lists changes oldest first, including stale and rejected ones: every change
/// of one task, or the changes of many filtered by project, repository, and
/// state. An
/// agent sees only its own project's tasks.
pub(crate) async fn handler(
    State(state): State<AppState>,
    caller: Caller,
    query: Result<Query<ListChangesQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    let status = query
        .status
        .as_deref()
        .map(ChangeStatus::parse)
        .transpose()
        .map_err(ApiError::validation)?;
    let filter = ChangeFilter {
        task_id: query.task_id,
        project_id: query.project_id,
        repository_id: query.repository_id,
        status,
        limit: query.limit,
    };
    let changes = state
        .store
        .query_changes(&filter, caller.project_scope())
        .await?;
    Ok(Json(ListChangesResponse { changes }))
}
