//! `POST /v1/tasks` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateTaskRequest, validate_create_task};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a task against a validated immutable Git baseline.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_task(&request).map_err(ApiError::validation)?;
    let task = state.store.create_task(request, &idempotency_key).await?;
    Ok((StatusCode::CREATED, Json(task)))
}
