//! `POST /v1/groups` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateGroupRequest, validate_required};

use crate::{auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a top-level or nested group inside an organization.
pub(crate) async fn handler(
    State(state): State<AppState>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let group = state
        .store
        .create_group(request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(group)))
}
