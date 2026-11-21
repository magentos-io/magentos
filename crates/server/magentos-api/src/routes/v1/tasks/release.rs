//! `POST /v1/tasks/{task_id}/release` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    Principal, ReleaseTaskRequest, TaskId, UserPrincipal, validate_lease_epoch,
};

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Returns a claimed task to `ready`, or replays the prior result for the key.
///
/// An agent releases only a lease it holds. The operator may release any
/// holder's lease, for example a stuck agent's, naming its current epoch.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(principal): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ReleaseTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(request.lease_epoch).map_err(ApiError::validation)?;
    let task = match principal {
        Principal::Agent(agent) => {
            state
                .store
                .release_task(task_id, agent, request, &idempotency_key)
                .await?
        }
        Principal::Operator | Principal::User(UserPrincipal { admin: true, .. }) => {
            state
                .store
                .release_task_as_operator(task_id, request, &idempotency_key)
                .await?
        }
        Principal::Worker | Principal::User(_) => {
            return Err(ApiError::Forbidden(
                "only the lease holder or an administrator releases a lease".into(),
            ));
        }
    };
    Ok((StatusCode::OK, Json(task)))
}
