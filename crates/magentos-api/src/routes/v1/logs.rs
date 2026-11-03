//! `/v1/logs` handlers for the change log.

use axum::{
    Json,
    extract::{Path, Query, State},
    response::IntoResponse,
};
use magentos_contracts::{ChangeLogEntryId, ChangeLogQuery, ResourceKind, validate_list_limit};
use uuid::Uuid;

use crate::{error::ApiError, state::AppState};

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
