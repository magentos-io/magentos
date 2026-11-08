//! `POST /v1/users` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateUserRequest, validate_required};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a user that can own projects and connections.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateUserRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let user = state.store.create_user(request, &idempotency_key).await?;
    Ok((StatusCode::CREATED, Json(user)))
}
