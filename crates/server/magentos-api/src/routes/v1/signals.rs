//! Telling runners things without being asked, and draining agents.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, State},
    response::{
        IntoResponse,
        sse::{KeepAlive, Sse},
    },
};
use magentos_contracts::{AgentCommandRequest, AgentDrainList, AgentId, Principal, capability};

use crate::{
    auth::{ActingUser, AgentCaller, Caller, CallerGrants},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// `GET /v1/agents/me/signals`: what concerns the calling agent, again
/// whenever it changes.
pub(crate) async fn stream(
    State(state): State<AppState>,
    AgentCaller(agent): AgentCaller,
) -> Result<impl IntoResponse, ApiError> {
    let events = state
        .attempt_feed
        .signals(agent, state.change_feed.commits());
    Ok((
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    ))
}

/// `POST /v1/agents/{agent_id}/commands`: drains or resumes an agent, for
/// whoever holds `io.magentos.agent.stop` on its project, or, when someone
/// owns the agent, for them and whoever holds `io.magentos.agent.stop_any`
/// there.
pub(crate) async fn command(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
    grants: CallerGrants,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<AgentCommandRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let location = state.store.agent_location(agent_id).await?;
    grants.require(capability::AGENT_STOP, location)?;
    Ok(Json(
        state
            .store
            .command_agent(agent_id, request, actor, &idempotency_key)
            .await?,
    ))
}

/// `GET /v1/agent-drains`: the agents asked to drain.
pub(crate) async fn drains(
    State(state): State<AppState>,
    Caller(principal): Caller,
    CallerGrants(grants): CallerGrants,
) -> Result<impl IntoResponse, ApiError> {
    if matches!(principal, Principal::Agent(_)) {
        return Err(ApiError::Forbidden("only people read drains".into()));
    }
    Ok(Json(AgentDrainList {
        agents: state
            .store
            .list_draining_agents(
                &grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY),
            )
            .await?,
    }))
}
