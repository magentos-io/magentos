//! `GET /v1/projects/{project_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::ProjectId;

use crate::{error::ApiError, state::AppState};

pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_project(project_id).await?))
}
