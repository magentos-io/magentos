//! `POST /v1/tasks/{task_id}/verification` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{SubmitVerificationRequest, TaskId, validate_submit_verification};

use crate::{
    auth::AgentCaller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Takes the report of a test or a review the caller holds the lease of: the
/// checks of a test, so far or finished, or a review's verdict and findings.
/// The change's merge is decided from these and the other reports, never from
/// this call alone.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SubmitVerificationRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_submit_verification(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .submit_verification(task_id, agent, request, &idempotency_key)
            .await?,
    ))
}
