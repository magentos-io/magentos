//! `PATCH /v1/tasks/{task_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{TaskId, UpdateTaskRequest, validate_update_task};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Changes a task's title, description, or priority, in any state.
///
/// Operator-only: an agent reads what it is asked to do, it never rewrites it.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_update_task(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .update_task(task_id, request, actor, &idempotency_key)
            .await?,
    ))
}
