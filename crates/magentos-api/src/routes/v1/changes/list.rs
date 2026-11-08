//! `GET /v1/changes?task_id=` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListChangesQuery, ListChangesResponse};

use crate::{auth::Caller, error::ApiError, state::AppState};

/// Lists every change proposed for one task, oldest first, including stale and
/// rejected ones. An agent sees only its own project's tasks.
pub(crate) async fn handler(
    State(state): State<AppState>,
    caller: Caller,
    query: Result<Query<ListChangesQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    let changes = state
        .store
        .list_proposed_changes(query.task_id, caller.project_scope())
        .await?;
    Ok(Json(ListChangesResponse { changes }))
}
