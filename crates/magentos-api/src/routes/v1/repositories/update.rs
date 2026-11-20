//! `PATCH /v1/repositories/{repository_id}` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{RepositoryId, UpdateRepositoryRequest};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Changes a repository's integration policy: the approvals a change needs
/// before the worker merges it, and how it merges.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(repository_id): Path<RepositoryId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateRepositoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .update_repository(repository_id, request, actor, &idempotency_key)
            .await?,
    ))
}
