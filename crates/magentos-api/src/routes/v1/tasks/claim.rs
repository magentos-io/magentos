//! `POST /v1/tasks/{task_id}/claim` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{ClaimTaskRequest, TaskId};

use crate::{
    auth::AgentCaller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Claims a task or replays the prior result for the supplied idempotency key.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ClaimTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let lease = state
        .store
        .claim_task(task_id, agent, request, &idempotency_key)
        .await?;
    Ok((StatusCode::OK, Json(lease)))
}
