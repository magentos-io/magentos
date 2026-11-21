//! `GET /v1/tasks/{task_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::TaskId;

use crate::{auth::Caller, error::ApiError, state::AppState};

/// Returns a task with its repository, project owner, Git connection, lease,
/// and tracker link. Credential material is never part of the response.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    caller: Caller,
) -> Result<impl IntoResponse, ApiError> {
    let task = state
        .store
        .get_task(task_id, caller.project_scope())
        .await?;
    Ok(Json(task))
}
