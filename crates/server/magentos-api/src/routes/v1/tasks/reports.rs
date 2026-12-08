//! `POST /v1/tasks/{task_id}/reports` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{ReportAttemptRequest, TaskId, validate_report_attempt};

use crate::{auth::AgentCaller, error::ApiError, json::ApiJson, state::AppState};

/// What the holder of the lease says its attempt is doing. It takes no
/// idempotency key: a line is stored once per number (docs/adr/0007).
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    ApiJson(request): ApiJson<ReportAttemptRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_report_attempt(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state.store.report_attempt(agent, task_id, &request).await?,
    ))
}
