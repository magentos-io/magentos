//! `GET /v1/connections/{connection_id}/issues` handler.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{
    ConnectionId, ListTrackerIssuesQuery, validate_tracker_page, validate_tracker_target,
};

use crate::{error::ApiError, state::AppState};

/// Lists the issues of one repository or project reached through a connection.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(connection_id): Path<ConnectionId>,
    query: Result<Query<ListTrackerIssuesQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_tracker_target(&query.target).map_err(ApiError::validation)?;
    let page = query.page();
    validate_tracker_page(&page).map_err(ApiError::validation)?;

    let tracker = state.tracker_connection(connection_id).await?;
    Ok(Json(
        tracker
            .adapter
            .list_issues(&tracker.context, &query.target, query.state, &page)
            .await?,
    ))
}
