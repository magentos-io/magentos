//! Agents and their tokens. Operator-only: the route policy refuses agent tokens.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    AgentId, AgentTokenId, CreateAgentRequest, IssueAgentTokenRequest, ListAgentTokensResponse,
    ListAgentsResponse, ProjectId, UpdateAgentRequest, validate_create_agent,
    validate_update_agent,
};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `POST /v1/projects/{project_id}/agents`: registers an agent in a project.
pub(crate) async fn create(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateAgentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_agent(&request).map_err(ApiError::validation)?;
    let agent = state
        .store
        .create_agent(project_id, request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(agent)))
}

/// `GET /v1/projects/{project_id}/agents`: lists a project's agents.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListAgentsResponse {
        agents: state.store.list_agents(project_id).await?,
    }))
}

/// `PATCH /v1/agents/{agent_id}`: records the harness and model an agent runs on.
///
/// Operator-only, like every route an agent token cannot reach. The profile is
/// a declaration for reporting; it never authorizes anything.
pub(crate) async fn update(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateAgentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_update_agent(&request).map_err(ApiError::validation)?;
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

/// `POST /v1/agents/{agent_id}/tokens`: issues a token, shown in this response only.
///
/// The body is optional: an empty one issues a token that never expires.
pub(crate) async fn issue_token(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let request = if body.iter().all(u8::is_ascii_whitespace) {
        IssueAgentTokenRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(ApiError::validation)?
    };
    let token = state
        .store
        .issue_agent_token(agent_id, request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(token)))
}

/// `GET /v1/agents/{agent_id}/tokens`: lists an agent's tokens without secrets.
pub(crate) async fn list_tokens(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListAgentTokensResponse {
        tokens: state.store.list_agent_tokens(agent_id).await?,
    }))
}

/// `DELETE /v1/agent-tokens/{token_id}`: revokes a token, from the next request on.
pub(crate) async fn revoke_token(
    State(state): State<AppState>,
    Path(token_id): Path<AgentTokenId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .revoke_agent_token(token_id, actor, &idempotency_key)
            .await?,
    ))
}
