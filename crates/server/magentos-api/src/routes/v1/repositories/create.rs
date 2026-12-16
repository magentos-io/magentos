//! `POST /v1/repositories` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateRepositoryRequest, validate_required};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Registers a Git repository under an existing project.
///
/// The policy keeps this with the deployment: the API fetches the remote
/// itself, so whoever names it chooses where the server connects, with the
/// credentials of any connection.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateRepositoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let repository = state
        .store
        .create_repository(request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(repository)))
}
