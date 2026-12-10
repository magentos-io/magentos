//! Tickets proposed from a discussion: `POST` and `GET
//! /v1/tasks/{task_id}/proposals`, and `POST
//! /v1/tasks/{task_id}/proposals/{proposal_id}/accept`.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    AcceptProposalRequest, ProposalId, ProposeTicketRequest, TaskId, validate_accept_proposal,
    validate_propose_ticket,
};

use crate::{
    auth::{AgentCaller, Caller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    routes::v1::attempts::may_watch,
    state::AppState,
};

/// The agent holding a discussion's lease proposes a ticket; it supersedes
/// the one still pending. The agent never creates the ticket itself.
pub(crate) async fn propose(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ProposeTicketRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_propose_ticket(&request).map_err(ApiError::validation)?;
    let proposal = state
        .store
        .propose_ticket(task_id, agent, request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(proposal)))
}

/// A discussion's proposals, oldest first, for whoever may watch it.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    caller: Caller,
) -> Result<impl IntoResponse, ApiError> {
    may_watch(&state, caller.0, task_id).await?;
    Ok(Json(
        state
            .store
            .list_ticket_proposals(task_id, caller.project_scope())
            .await?,
    ))
}

/// A person turns a pending proposal into a work task, which closes the
/// discussion. The response is the new task.
pub(crate) async fn accept(
    State(state): State<AppState>,
    Path((task_id, proposal_id)): Path<(TaskId, ProposalId)>,
    Caller(principal): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<AcceptProposalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_accept_proposal(&request).map_err(ApiError::validation)?;
    may_watch(&state, principal, task_id).await?;
    let actor = principal.acting_user();
    let task = state
        .store
        .accept_ticket_proposal(task_id, proposal_id, request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(task)))
}
