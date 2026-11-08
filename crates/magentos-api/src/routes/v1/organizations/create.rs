//! `POST /v1/organizations` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateOrganizationRequest, validate_required};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates an organization that can own projects and connections.
pub(crate) async fn handler(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateOrganizationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let organization = state
        .store
        .create_organization(request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(organization)))
}
