//! `GET /v1/connections/{connection_id}/issue` handler.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{ConnectionId, GetTrackerIssueQuery, validate_tracker_external_id};

use crate::{error::ApiError, state::AppState};

/// Reads one issue, identified by its canonical `external_id`, through a connection.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(connection_id): Path<ConnectionId>,
    query: Result<Query<GetTrackerIssueQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_tracker_external_id(&query.external_id).map_err(ApiError::validation)?;

    let tracker = state.tracker_connection(connection_id).await?;
    Ok(Json(
        tracker
            .adapter
            .get_issue(&tracker.context, &query.external_id)
            .await?,
    ))
}
