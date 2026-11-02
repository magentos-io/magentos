//! `POST /v1/organizations` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateOrganizationRequest, validate_required};

use crate::{error::ApiError, state::AppState};

/// Creates an organization that can own projects and connections.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Json(request): Json<CreateOrganizationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let organization = state.store.create_organization(request).await?;
    Ok((StatusCode::CREATED, Json(organization)))
}
