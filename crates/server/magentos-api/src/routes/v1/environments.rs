//! `/v1/{organizations|users|projects|repositories}/{id}/environments` and
//! `/variables` handlers (ADR 0013).
//!
//! Variables are plain settings kept in the database. An environment's
//! secrets keep their values in the vault, so deleting an environment deletes
//! those values first, before its record, as deleting a secret does.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    EnvironmentChangeId, EnvironmentQuery, ListEnvironmentChangesResponse,
    ListEnvironmentRevisionsResponse, ListEnvironmentsResponse, ListVariablesResponse,
    ProposeEnvironmentChangeRequest, PutEnvironmentRequest, RollbackEnvironmentRequest,
    SetVariableRequest, TaskId, validate_lease_epoch, validate_propose_environment_change,
    validate_put_environment, validate_set_variable,
};

use super::secrets::ScopePath;
use crate::{
    auth::{ActingUser, AgentCaller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// Lists the environments a scope defines.
pub(crate) async fn list(
    State(state): State<AppState>,
    path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListEnvironmentsResponse {
        environments: state.store.list_environments(path.scope()).await?,
    }))
}

/// Creates an environment, or changes its settings.
pub(crate) async fn put(
    State(state): State<AppState>,
    mut path: ScopePath,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<PutEnvironmentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.environment()?;
    validate_put_environment(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .put_environment(path.scope(), name, request, actor, &idempotency_key)
            .await?,
    ))
}

/// Deletes an environment with its variables and secrets: the secrets'
/// values from the vault first.
pub(crate) async fn delete(
    State(state): State<AppState>,
    mut path: ScopePath,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.environment()?;
    let scope = path.scope();
    let secrets = state.store.environment_secrets(scope, &name).await?;
    if !secrets.is_empty() {
        let vault = state.secret_store()?;
        for secret in secrets {
            vault
                .delete(secret.scope, secret.environment.as_ref(), &secret.name)
                .await?;
        }
    }
    Ok(Json(
        state
            .store
            .delete_environment(scope, name, actor, &idempotency_key)
            .await?,
    ))
}

/// Lists the variables a scope defines.
pub(crate) async fn list_variables(
    State(state): State<AppState>,
    path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListVariablesResponse {
        variables: state.store.list_variables(path.scope()).await?,
    }))
}

/// Sets a variable.
pub(crate) async fn set_variable(
    State(state): State<AppState>,
    mut path: ScopePath,
    Query(EnvironmentQuery { environment }): Query<EnvironmentQuery>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SetVariableRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.secret_name()?;
    validate_set_variable(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .set_variable(
                path.scope(),
                environment,
                name,
                request,
                actor,
                &idempotency_key,
            )
            .await?,
    ))
}

/// Deletes a variable.
pub(crate) async fn delete_variable(
    State(state): State<AppState>,
    mut path: ScopePath,
    Query(EnvironmentQuery { environment }): Query<EnvironmentQuery>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.secret_name()?;
    Ok(Json(
        state
            .store
            .delete_variable(path.scope(), environment, name, actor, &idempotency_key)
            .await?,
    ))
}

/// Lists the revisions of an environment, newest first.
pub(crate) async fn history(
    State(state): State<AppState>,
    mut path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.environment()?;
    Ok(Json(ListEnvironmentRevisionsResponse {
        revisions: state
            .store
            .list_environment_revisions(path.scope(), &name)
            .await?,
    }))
}

/// What an environment held at one revision.
pub(crate) async fn revision(
    State(state): State<AppState>,
    mut path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.environment()?;
    let revision = path.revision()?;
    Ok(Json(
        state
            .store
            .get_environment_revision(path.scope(), &name, revision)
            .await?,
    ))
}

/// Returns an environment's settings and variables to a revision.
pub(crate) async fn rollback(
    State(state): State<AppState>,
    mut path: ScopePath,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<RollbackEnvironmentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.environment()?;
    if request.revision < 1 {
        return Err(ApiError::validation("a revision is a positive number"));
    }
    Ok(Json(
        state
            .store
            .rollback_environment(
                path.scope(),
                name,
                request.revision,
                actor,
                &idempotency_key,
            )
            .await?,
    ))
}

/// An agent holding a task's lease proposes an edit to its environment.
pub(crate) async fn propose_change(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ProposeEnvironmentChangeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(request.lease_epoch).map_err(ApiError::validation)?;
    validate_propose_environment_change(&request).map_err(ApiError::validation)?;
    let change = state
        .store
        .propose_environment_change(task_id, agent, request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(change)))
}

/// The changes agents proposed for a scope's environments.
pub(crate) async fn list_changes(
    State(state): State<AppState>,
    path: ScopePath,
    Query(query): Query<ChangesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListEnvironmentChangesResponse {
        changes: state
            .store
            .list_environment_changes(path.scope(), query.pending.unwrap_or(false))
            .await?,
    }))
}

/// Approves a proposed change: it is applied and the revision rises.
pub(crate) async fn approve_change(
    State(state): State<AppState>,
    Path(change_id): Path<EnvironmentChangeId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .decide_environment_change(change_id, true, actor, &idempotency_key)
            .await?,
    ))
}

/// Rejects a proposed change: nothing is applied.
pub(crate) async fn reject_change(
    State(state): State<AppState>,
    Path(change_id): Path<EnvironmentChangeId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .decide_environment_change(change_id, false, actor, &idempotency_key)
            .await?,
    ))
}

/// `?pending=true` lists only the changes still waiting.
#[derive(serde::Deserialize)]
pub(crate) struct ChangesQuery {
    pending: Option<bool>,
}
