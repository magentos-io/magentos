//! `GET /v1/connections` handler.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ListConnectionsQuery, ListConnectionsResponse, validate_list_limit};

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    query: Result<Query<ListConnectionsQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(ListConnectionsResponse {
        connections: state
            .store
            .list_connections(
                query.user_id,
                query.organization_id,
                query.project_id,
                query.provider,
                query.status,
                query.limit,
            )
            .await?,
    }))
}
