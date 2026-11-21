//! `POST /v1/tasks/{task_id}/requeue` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{RequeueTaskRequest, TaskId};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Sends a failed or blocked task back to `ready` with more attempts.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<RequeueTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .requeue_task(task_id, request, actor, &idempotency_key)
            .await?,
    ))
}
