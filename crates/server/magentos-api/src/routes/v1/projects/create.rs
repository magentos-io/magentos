//! `POST /v1/projects` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateProjectRequest, validate_required};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a project that owns repositories and future policies.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateProjectRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let project = state
        .store
        .create_project(request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(project)))
}
