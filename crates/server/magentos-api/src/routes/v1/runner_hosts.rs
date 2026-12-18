//! Runner hosts. An agent registers the host it runs on with its own token;
//! administrators read them.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{
    RegisterRunnerHostRequest, ReportAvailabilityRequest, RunnerHostId, RunnerHostList,
    TrustRunnerHostRequest, validate_register_runner_host, validate_report_availability,
};

use crate::{
    auth::{ActingUser, AgentCaller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// `PUT /v1/runner-hosts/{host_id}`: registers the host the calling agent
/// runs on, and links the agent to it.
pub(crate) async fn register(
    State(state): State<AppState>,
    Path(host_id): Path<RunnerHostId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<RegisterRunnerHostRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_register_runner_host(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .register_runner_host(agent, host_id, request, &idempotency_key)
            .await?,
    ))
}

/// `PUT /v1/runner-hosts/{host_id}/availability`: what the host's slots are
/// doing, reported by one of its agents.
pub(crate) async fn report_availability(
    State(state): State<AppState>,
    Path(host_id): Path<RunnerHostId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ReportAvailabilityRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_report_availability(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .report_runner_host_availability(agent, host_id, request, &idempotency_key)
            .await?,
    ))
}

/// `GET /v1/runner-hosts`: every runner host, most recently reported first.
pub(crate) async fn list(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(RunnerHostList {
        hosts: state.store.list_runner_hosts().await?,
    }))
}

/// `GET /v1/runner-hosts/{host_id}`: one runner host.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(host_id): Path<RunnerHostId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_runner_host(host_id).await?))
}

/// `PUT /v1/runner-hosts/{host_id}/trust`: an operator trusts a host, or
/// stops. Only a trusted host's signature lets the server seal secrets to a
/// key its runner made.
pub(crate) async fn trust(
    State(state): State<AppState>,
    Path(host_id): Path<RunnerHostId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<TrustRunnerHostRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .trust_runner_host(host_id, request.trusted, actor, &idempotency_key)
            .await?,
    ))
}
