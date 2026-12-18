//! `POST /v1/tasks/{task_id}/split` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{SplitTaskRequest, TaskId};

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Splits a task into subtasks within the limits. A person needs
/// `io.magentos.task.create` on the task; an agent needs a duty that holds
/// `io.magentos.task.split`, the lease of a plan task under it, and limits in
/// `direct` mode (the storage layer checks all three). With `dry_run` nothing
/// is created and the answer says how the split would stand.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SplitTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let dry_run = request.dry_run;
    let response = state
        .store
        .split_task(&caller, task_id, request, &idempotency_key)
        .await?;
    Ok((
        if dry_run {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(response),
    ))
}
