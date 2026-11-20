//! `PUT /v1/repositories/{repository_id}/connection` handler.

use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    response::IntoResponse,
};
use magentos_contracts::{RepositoryId, SetRepositoryConnectionRequest};

use crate::{auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Points a repository at another connection, or detaches it with `null`.
///
/// An operator action: once authentication exists, only operators may call it.
pub(crate) async fn set(
    State(state): State<AppState>,
    Path(repository_id): Path<RepositoryId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    request: Result<Json<SetRepositoryConnectionRequest>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(request) = request.map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .set_repository_connection(repository_id, request, actor, &idempotency_key)
            .await?,
    ))
}
