//! `GET /v1/projects` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListProjectsQuery, ListProjectsResponse, validate_list_limit};

use crate::{error::ApiError, routes::v1::tags::selector, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    query: Result<Query<ListProjectsQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    let tag = selector(query.tag.as_deref())?;
    Ok(Json(ListProjectsResponse {
        projects: state
            .store
            .list_projects(
                query.organization_id,
                query.user_id,
                tag.as_ref(),
                query.limit,
            )
            .await?,
    }))
}
