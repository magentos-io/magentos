//! `GET /v1/repositories` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListRepositoriesQuery, ListRepositoriesResponse, validate_list_limit};

use crate::{error::ApiError, routes::v1::tags::selector, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    query: Result<Query<ListRepositoriesQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    let tag = selector(query.tag.as_deref())?;
    Ok(Json(ListRepositoriesResponse {
        repositories: state
            .store
            .list_repositories(query.project_id, tag.as_ref(), query.limit)
            .await?,
    }))
}
