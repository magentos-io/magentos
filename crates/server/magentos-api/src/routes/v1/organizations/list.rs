//! `GET /v1/organizations` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListOrganizationsQuery, ListOrganizationsResponse, validate_list_limit};

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    query: Result<Query<ListOrganizationsQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(ListOrganizationsResponse {
        organizations: state.store.list_organizations(query.limit).await?,
    }))
}
