//! `POST /v1/tasks/{task_id}/renew` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{RenewTaskRequest, TaskId, validate_lease_epoch};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Extends a lease the caller holds, or replays the prior result for the key.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<RenewTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(request.lease_epoch).map_err(ApiError::validation)?;
    let lease = state
        .store
        .renew_task(task_id, request, &idempotency_key)
        .await?;
    Ok((StatusCode::OK, Json(lease)))
}
