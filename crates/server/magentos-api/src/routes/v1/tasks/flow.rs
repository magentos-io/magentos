//! `/v1/tasks/{task_id}/flow`: running a flow on a task.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{StartFlowRequest, TaskId};

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `POST`: runs a flow on a task that is not a subtask. The flow must fit the
/// duty matrix as it stands.
pub(crate) async fn start(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<StartFlowRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let run = state
        .store
        .start_flow(&caller, task_id, request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(run)))
}

/// `GET`: the task's flow run.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_flow_run(task_id).await?))
}

/// `POST /approve`: approves the step the run waits for.
pub(crate) async fn approve(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .approve_flow_step(&caller, task_id, &idempotency_key)
            .await?,
    ))
}
