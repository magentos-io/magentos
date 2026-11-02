//! `POST /v1/tasks/{task_id}/claim` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use magentos_contracts::{ClaimTaskRequest, TaskId};

use crate::{error::ApiError, state::AppState};

/// Claims a task or replays the prior result for the supplied idempotency key.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    headers: HeaderMap,
    Json(request): Json<ClaimTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let idempotency_key = require_idempotency_key(&headers)?;
    let lease = state
        .store
        .claim_task(task_id, request, idempotency_key)
        .await?;
    Ok((StatusCode::OK, Json(lease)))
}

fn require_idempotency_key(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::Validation("Idempotency-Key header is required".to_owned()))
}
