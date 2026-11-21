//! `GET /v1/organizations/{organization_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::OrganizationId;

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_organization(organization_id).await?))
}
