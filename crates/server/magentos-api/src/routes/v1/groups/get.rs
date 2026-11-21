//! `GET /v1/groups/{group_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::GroupId;

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(group_id): Path<GroupId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_group(group_id).await?))
}
