//! `POST /v1/tasks/{task_id}/changes` handler.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    GuardrailVerdict, Moment, ProposeChangeRequest, TaskId, validate_propose_change,
};
use magentos_providers::ProviderError;
use magentos_worker::guardrails::{self, JudgeError, Subject};

use crate::{
    auth::AgentCaller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Publishes the result of a leased task as a change, after checking with the
/// Git host that the branch really carries it.
///
/// The order matters. Everything that needs the network runs before the
/// transaction that records the change, and each step is cheaper or safer
/// than the one after it:
///
/// 1. A repeat of a request that already succeeded returns its stored outcome.
///    The branch may have moved since, and re-verifying it would turn a retry
///    into a spurious conflict.
/// 2. A snapshot of the lease and task state refuses a caller that could not
///    propose anyway, so an agent without a valid lease cannot use Magentos'
///    credential to probe branches.
/// 3. The Git host confirms the branch points at the proposed commit and
///    builds on the task's base.
/// 4. The transaction in `propose_change` repeats the state checks under lock
///    and is the only authority on whether the change is recorded.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ProposeChangeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_propose_change(&request).map_err(ApiError::validation)?;

    if let Some(change) = state
        .store
        .replay_proposed_change(task_id, agent, &request, &idempotency_key)
        .await?
    {
        return Ok((StatusCode::CREATED, Json(change)));
    }

    let target = state
        .store
        .prepare_change_proposal(task_id, agent, &request)
        .await?;

    // A result nobody can check is not accepted: the agent's word is not evidence.
    let connection_id = target.connection_id.ok_or_else(|| {
        ProviderError::Unsupported(
            "the repository has no connection, so the branch cannot be verified".to_owned(),
        )
    })?;
    let host = state.git_host_connection(connection_id).await?;
    let repository = host.adapter.repository_target(&target.git_remote_url)?;
    host.adapter
        .inspect_branch(
            &host.context,
            &repository,
            &request.branch,
            &target.base_sha,
        )
        .await?
        .verify_result(&request.result_sha)?;

    // The guardrails judge the change before it is recorded; a denial refuses it.
    let judged = guardrails::judge(
        &state.store,
        host.adapter.as_ref(),
        &host.context,
        &repository,
        Subject {
            task_id,
            moment: Moment::Propose,
            target_ref: &target.default_ref,
            base_sha: &target.base_sha,
            result_sha: &request.result_sha,
            checks: Default::default(),
        },
    )
    .await
    .map_err(|error| match error {
        JudgeError::Storage(error) => ApiError::from(error),
        JudgeError::Provider(error) => ApiError::from(error),
    })?;
    if let Some(decision) = judged
        && let GuardrailVerdict::Deny { guardrails } = decision.verdict
    {
        return Err(ApiError::Forbidden(format!(
            "refused by guardrail: {}",
            guardrails.join(", ")
        )));
    }

    let change = state
        .store
        .propose_change(task_id, agent, request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(change)))
}
