//! `POST /v1/tasks/next` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::NextTaskRequest;

use crate::{
    auth::AgentCaller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Claims the next eligible task for the calling agent, or replays the prior
/// result for the supplied idempotency key.
pub(crate) async fn handler(
    State(state): State<AppState>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<NextTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let next = state
        .store
        .next_task(agent, request, &idempotency_key)
        .await?;
    Ok((StatusCode::OK, Json(next)))
}
