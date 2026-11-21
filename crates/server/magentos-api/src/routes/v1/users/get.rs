//! `GET /v1/users/{user_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::UserId;

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(user_id): Path<UserId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_user(user_id).await?))
}
