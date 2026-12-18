//! `GET /v1/tasks/{task_id}/environment?lease_epoch=` handler.
//!
//! What the lease holder receives from the task's scopes and environment,
//! variables and secrets together, in one answer that is never stored: a read
//! takes no idempotency key, and `Cache-Control: no-store` keeps it out of
//! caches. The secrets' values come from the vault, and a deployment with no
//! vault serves the variables all the same.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::header::CACHE_CONTROL,
    response::IntoResponse,
};
use magentos_contracts::{TaskEnvironmentResponse, TaskId, TaskSecretsQuery, validate_lease_epoch};

use super::secrets::read_values;
use crate::{auth::AgentCaller, error::ApiError, state::AppState};

/// Returns the task's environment to the lease holder.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    Query(query): Query<TaskSecretsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(query.lease_epoch).map_err(ApiError::validation)?;
    let delivered = state
        .store
        .task_environment(task_id, agent, query.lease_epoch)
        .await?;
    // This route cannot prove a trusted host: an environment that asks for
    // one sends its secrets only through the parcel (ADR 0019).
    if delivered.secrets_need_trusted_host && !delivered.secrets.is_empty() {
        return Err(ApiError::Forbidden(
            "this environment sends its secrets only through the task's parcel".to_owned(),
        ));
    }
    let secrets = read_values(&state, task_id, agent, query.lease_epoch, delivered.secrets).await?;
    Ok((
        [(CACHE_CONTROL, "no-store")],
        Json(TaskEnvironmentResponse {
            environment: delivered.selected,
            variables: delivered.variables,
            secrets,
        }),
    ))
}
