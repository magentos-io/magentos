//! `PATCH /v1/projects/{project_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{ProjectId, UpdateProjectRequest, validate_update_project};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Renames a project or sets the longest lease an agent of it may hold.
///
/// Operator-only, like every route an agent token cannot reach. The new cap
/// applies to the next claim or renewal; a lease already granted keeps its expiry.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateProjectRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_update_project(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .update_project(project_id, request, actor, &idempotency_key)
            .await?,
    ))
}
