//! `POST /v1/tasks/{task_id}/release` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{ReleaseTaskRequest, TaskId, validate_lease_epoch};

use crate::{
    auth::AgentCaller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Returns a claimed task to `ready`, or replays the prior result for the key.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ReleaseTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(request.lease_epoch).map_err(ApiError::validation)?;
    let task = state
        .store
        .release_task(task_id, agent, request, &idempotency_key)
        .await?;
    Ok((StatusCode::OK, Json(task)))
}
