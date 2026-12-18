//! `/v1/{organizations|users|projects|repositories}/{id}/environments` and
//! `/variables` handlers (ADR 0013).
//!
//! Variables are plain settings kept in the database. An environment's
//! secrets keep their values in the vault, so deleting an environment deletes
//! those values first, before its record, as deleting a secret does.

use axum::{
    Json,
    extract::{Query, State},
    response::IntoResponse,
};
use magentos_contracts::{
    EnvironmentQuery, ListEnvironmentRevisionsResponse, ListEnvironmentsResponse,
    ListVariablesResponse, PutEnvironmentRequest, RollbackEnvironmentRequest, SetVariableRequest,
    validate_put_environment, validate_set_variable,
};

use super::secrets::ScopePath;
use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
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
