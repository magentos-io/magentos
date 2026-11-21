//! `GET /v1/connections/{connection_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::ConnectionId;

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(connection_id): Path<ConnectionId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_connection(connection_id).await?))
}
