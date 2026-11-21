//! `GET /v1/repositories/{repository_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::RepositoryId;

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(repository_id): Path<RepositoryId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_repository(repository_id).await?))
}
