//! `GET /v1/connections/{connection_id}/discover` handler.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ConnectionId, TrackerPageRequest, validate_tracker_page};

use crate::{error::ApiError, state::AppState};

/// Lists the repositories or projects the connection can reach.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(connection_id): Path<ConnectionId>,
    query: Result<Query<TrackerPageRequest>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(page) = query.map_err(ApiError::validation)?;
    validate_tracker_page(&page).map_err(ApiError::validation)?;

    let tracker = state.tracker_connection(connection_id).await?;
    Ok(Json(
        tracker.adapter.discover(&tracker.context, &page).await?,
    ))
}
