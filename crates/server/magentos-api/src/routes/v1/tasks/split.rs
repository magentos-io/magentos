//! `POST /v1/tasks/{task_id}/split` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{SplitTaskRequest, TaskId};

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Splits a task into subtasks within the limits. A person needs
/// `io.magentos.task.create` on the task; an agent needs a duty that holds
/// `io.magentos.task.split`, the lease of a plan task under it, and limits in
/// `direct` mode (the storage layer checks all three). With `dry_run` nothing
/// is created and the answer says how the split would stand.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SplitTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let dry_run = request.dry_run;
    let response = state
        .store
        .split_task(&caller, task_id, request, &idempotency_key)
        .await?;
    Ok((
        if dry_run {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        },
        Json(response),
    ))
}

/// `POST /v1/tasks/{task_id}/needs-split`: the holder of the lease says the
/// work is too big. When the limits allow it, a plan task is made for a
/// planner; otherwise nothing is made and the work goes on.
pub(crate) async fn needs_split(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<magentos_contracts::NeedsSplitRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let magentos_contracts::Principal::Agent(agent) = caller else {
        return Err(ApiError::Forbidden(
            "only the agent that holds the lease says a task needs splitting".into(),
        ));
    };
    Ok(Json(
        state
            .store
            .request_split(agent, task_id, request, &idempotency_key)
            .await?,
    ))
}

/// `GET /v1/tasks/{task_id}/split-proposals`: the splits agents proposed.
pub(crate) async fn proposals(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(magentos_contracts::ListSplitProposalsResponse {
        proposals: state.store.list_split_proposals(task_id).await?,
    }))
}

/// `POST /v1/tasks/{task_id}/split-proposals/{proposal_id}/answer`: a person
/// accepts a proposed split, which creates its subtasks, or rejects it.
pub(crate) async fn answer_proposal(
    State(state): State<AppState>,
    Path((task_id, proposal_id)): Path<(TaskId, uuid::Uuid)>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<magentos_contracts::AnswerSplitProposalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .answer_split_proposal(&caller, task_id, proposal_id, request, &idempotency_key)
            .await?,
    ))
}
