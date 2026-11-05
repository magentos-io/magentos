//! `GET /v1/changes/{change_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::ChangeId;

use crate::{error::ApiError, state::AppState};

/// Reads one proposed change.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(change_id): Path<ChangeId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_proposed_change(change_id).await?))
}
