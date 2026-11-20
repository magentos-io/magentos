//! `/v1/dependencies` and `/v1/tasks/{task_id}/dependencies/{depends_on_task_id}`
//! handlers: which tasks wait on which.

use axum::{
    Json,
    extract::{Path, Query, State},
    response::IntoResponse,
};
use magentos_contracts::{ListDependenciesQuery, TaskId};

use crate::{auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// The dependencies in scope, with every task they name.
pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListDependenciesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.list_dependencies(&query).await?))
}

/// Makes the task wait on another of its project.
pub(crate) async fn add(
    State(state): State<AppState>,
    Path((task_id, depends_on)): Path<(TaskId, TaskId)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .add_dependency(task_id, depends_on, actor, &idempotency_key)
            .await?,
    ))
}

/// Stops the task waiting on another.
pub(crate) async fn remove(
    State(state): State<AppState>,
    Path((task_id, depends_on)): Path<(TaskId, TaskId)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .remove_dependency(task_id, depends_on, actor, &idempotency_key)
            .await?,
    ))
}
