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
use magentos_contracts::{AgentCommandRequest, AgentDrainList, AgentId, Principal};

use crate::{
    auth::{ActingUser, AgentCaller, Caller},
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

/// `POST /v1/agents/{agent_id}/commands`: drains or resumes an agent. The
/// operator and administrators for any agent, a user for their projects'.
pub(crate) async fn command(
    State(state): State<AppState>,
    Path(agent_id): Path<AgentId>,
    Caller(principal): Caller,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<AgentCommandRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if !principal.administers() {
        let owns = match principal {
            Principal::User(user) => {
                state
                    .store
                    .owns_agent_project(user.user_id, agent_id)
                    .await?
            }
            _ => false,
        };
        if !owns {
            return Err(ApiError::Forbidden(
                "only the project's owner or an administrator commands its agents".into(),
            ));
        }
    }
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
) -> Result<impl IntoResponse, ApiError> {
    let owner = match principal {
        _ if principal.administers() => None,
        Principal::User(user) => Some(user.user_id),
        _ => return Err(ApiError::Forbidden("only people read drains".into())),
    };
    Ok(Json(AgentDrainList {
        agents: state.store.list_draining_agents(owner).await?,
    }))
}
