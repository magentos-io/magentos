//! `GET /v1/users` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListUsersQuery, ListUsersResponse, validate_list_limit};

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    query: Result<Query<ListUsersQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(ListUsersResponse {
        users: state.store.list_users(query.limit).await?,
    }))
}
