//! `POST /v1/connections/{connection_id}/issues` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{ConnectionId, CreateTrackerIssueRequest, validate_create_tracker_issue};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Opens an issue in a tracker through a connection, once per key: a repeat
/// returns the issue the first call opened.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(connection_id): Path<ConnectionId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateTrackerIssueRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_tracker_issue(&request).map_err(ApiError::validation)?;
    if let Some(replay) = state
        .store
        .stored_tracker_issue(connection_id, &request, &idempotency_key)
        .await?
    {
        return Ok((StatusCode::CREATED, Json(replay)));
    }
    let tracker = state.tracker_connection(connection_id).await?;
    let issue = tracker
        .adapter
        .create_issue(&tracker.context, &request.target, &request.issue())
        .await?;
    let issue = state
        .store
        .record_tracker_issue(connection_id, &request, issue, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(issue)))
}
