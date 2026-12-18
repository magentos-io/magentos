//! Agents. The route policy refuses agent tokens. Their keys are the
//! identity service's (`/identity/v1/agents/{agent_id}/tokens`).
//!
//! The person who registers an agent owns it; others see it only with
//! `io.magentos.agent.read_any` on its project (`docs/AUTHORIZATION.md`).

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    AgentId, CreateAgentRequest, ListAgentsResponse, ProjectId, UpdateAgentRequest, capability,
    validate_create_agent, validate_update_agent,
};
use magentos_domain::authorization::Location;

use crate::{
    auth::{ActingUser, CallerGrants},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// `POST /v1/projects/{project_id}/agents`: registers an agent in a project,
/// which belongs to the person who registers it; the operator's belongs to
/// no one.
pub(crate) async fn create(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
    ActingUser(actor): ActingUser,
    grants: CallerGrants,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateAgentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_agent(&request).map_err(ApiError::validation)?;
    // A duty other than the default decides what the agent may take and do,
    // so choosing one is the matrix's capability, not a profile edit.
    if request
        .duty
        .as_deref()
        .is_some_and(|duty| duty != magentos_contracts::DUTY_DEVELOPER)
    {
        let location = state.store.project_location(project_id).await?;
        grants.require(capability::DOCUMENT_MANAGE, location)?;
    }
    let agent = state
        .store
        .create_agent(project_id, request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(agent)))
}

/// `GET /v1/projects/{project_id}/agents`: lists a project's agents that
/// the caller sees: those no one owns, their own, and other people's where
/// they hold `io.magentos.agent.read_any`.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
    CallerGrants(grants): CallerGrants,
) -> Result<impl IntoResponse, ApiError> {
    let mut agents = state.store.list_agents(project_id).await?;
    let project = state
        .store
        .project_location(project_id)
        .await?
        .unwrap_or_default();
    let reach = grants.agent_reach(capability::CATALOG_READ, capability::AGENT_READ_ANY);
    agents.retain(|agent| {
        let location = Location {
            agent: agent.owner_id.map(|_| agent.id),
            ..project
        };
        reach.covers(agent.id, agent.owner_id.is_some(), location)
    });
    Ok(Json(ListAgentsResponse { agents }))
}

/// `PATCH /v1/agents/{agent_id}`: records the harness and model an agent runs on.
///
/// Operator-only, like every route an agent token cannot reach. The profile is
/// a declaration for reporting; it never authorizes anything.
pub(crate) async fn update(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
    ActingUser(actor): ActingUser,
    grants: CallerGrants,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateAgentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_update_agent(&request).map_err(ApiError::validation)?;
    if request.duty.is_some() {
        let location = state.store.agent_location(agent_id).await?;
        grants.require(capability::DOCUMENT_MANAGE, location)?;
    }
    Ok(Json(
        state
            .store
            .update_agent(agent_id, request, actor, &idempotency_key)
            .await?,
    ))
}

/// `POST /v1/agents/{agent_id}/disable`: stops all of an agent's tokens.
pub(crate) async fn disable(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .disable_agent(agent_id, actor, &idempotency_key)
            .await?,
    ))
}
