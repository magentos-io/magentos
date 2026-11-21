//! `POST /v1/connections` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{
    CreateConnectionRequest, validate_connection_credential, validate_required,
};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a connection while persisting credential material only as ciphertext.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateConnectionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    validate_connection_credential(request.auth_method, request.credential.as_deref())
        .map_err(ApiError::validation)?;
    state.connection_providers.validate_connection(
        &request.provider,
        request.auth_method,
        &request.provider_config,
    )?;
    let connection = state
        .store
        .create_connection(request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(connection)))
}
