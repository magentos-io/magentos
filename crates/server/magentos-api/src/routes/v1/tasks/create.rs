//! `POST /v1/tasks` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateTaskRequest, capability, validate_create_task};

use crate::{auth::CallerGrants, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a task against a validated immutable Git baseline.
pub(crate) async fn handler(
    State(state): State<AppState>,
    grants: CallerGrants,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_task(&request).map_err(ApiError::validation)?;
    let location = state
        .store
        .repository_location(request.repository_id)
        .await?;
    grants.require(capability::TASK_CREATE, location)?;
    let task = state.store.create_task(request, &idempotency_key).await?;
    Ok((StatusCode::CREATED, Json(task)))
}
