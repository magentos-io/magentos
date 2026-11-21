//! `GET /v1/groups` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListGroupsQuery, ListGroupsResponse, validate_list_limit};

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    query: Result<Query<ListGroupsQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(ListGroupsResponse {
        groups: state
            .store
            .list_groups(
                query.organization_id,
                query.parent_group_id,
                query.user_id,
                query.limit,
            )
            .await?,
    }))
}
