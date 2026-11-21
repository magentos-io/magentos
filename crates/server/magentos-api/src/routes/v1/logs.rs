//! `/v1/logs` handlers for the change log.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::HeaderMap,
    response::{
        IntoResponse,
        sse::{KeepAlive, Sse},
    },
};
use magentos_contracts::{
    ChangeLogEntryId, ChangeLogPosition, ChangeLogQuery, ChangeLogStreamQuery, ResourceKind,
    validate_change_log_position, validate_list_limit,
};
use uuid::Uuid;

use crate::{error::ApiError, state::AppState};

/// Header in which an SSE client sends back the last event ID it received.
const LAST_EVENT_ID: &str = "last-event-id";
/// How often an idle stream sends a comment, so proxies keep it open.
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// Reads the whole change log, newest first.
pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<ChangeLogQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(state.store.list_changes(&query).await?))
}

/// Returns one entry with its full before and after states.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(entry_id): Path<ChangeLogEntryId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_change(entry_id).await?))
}

/// Reads the history of one resource, which remains readable after deletion.
pub(crate) async fn resource(
    State(state): State<AppState>,
    Path((_, id)): Path<(ResourceKind, Uuid)>,
    Query(query): Query<ChangeLogQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(state.store.list_resource_changes(id, &query).await?))
}

/// Streams committed changes as server-sent events, one per transaction.
///
/// The stream resumes after the client's `Last-Event-ID`, else after `after`,
/// else from the next commit. The start is fixed before the response begins,
/// so a client that reads current state once the stream opens misses nothing.
pub(crate) async fn stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ChangeLogStreamQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    let resume = headers
        .get(LAST_EVENT_ID)
        .map(|value| {
            value
                .to_str()
                .unwrap_or_default()
                .parse::<ChangeLogPosition>()
        })
        .transpose()
        .map_err(ApiError::validation)?;
    let after = match resume.or(query.after) {
        Some(position) => {
            validate_change_log_position(position).map_err(ApiError::validation)?;
            position
        }
        None => state.store.change_log_head().await?,
    };

    let events = state.change_feed.follow(after, query);
    Ok((
        // Proxies such as nginx would otherwise hold events back in a buffer.
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    ))
}
