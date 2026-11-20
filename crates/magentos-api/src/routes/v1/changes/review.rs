//! `POST /v1/changes/{change_id}/approve` and `/reject` handlers.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{ChangeId, ReviewChangeRequest};

use crate::{
    auth::{ActingUser, Caller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// Approves an open change. The worker merges it once its checks pass and
/// it has the approvals its repository requires.
pub(crate) async fn approve(
    State(state): State<AppState>,
    Path(change_id): Path<ChangeId>,
    caller: Caller,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ReviewChangeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .approve_change(
                change_id,
                request,
                actor,
                caller.project_scope(),
                &idempotency_key,
            )
            .await?,
    ))
}

/// Rejects an open change, which ends it and sends its task back to the
/// queue while it has attempts left.
pub(crate) async fn reject(
    State(state): State<AppState>,
    Path(change_id): Path<ChangeId>,
    caller: Caller,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ReviewChangeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .reject_change(
                change_id,
                request,
                actor,
                caller.project_scope(),
                &idempotency_key,
            )
            .await?,
    ))
}
