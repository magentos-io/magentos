//! `POST /v1/tasks` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateTaskRequest, validate_git_sha, validate_required};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a task against a validated immutable Git baseline.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("title", &request.title).map_err(ApiError::validation)?;
    validate_git_sha(&request.base_sha).map_err(ApiError::validation)?;
    if let Some(link) = request.external_link.as_ref() {
        validate_required("external_link.external_id", &link.external_id)
            .map_err(ApiError::validation)?;
    }
    let task = state.store.create_task(request, &idempotency_key).await?;
    Ok((StatusCode::CREATED, Json(task)))
}
