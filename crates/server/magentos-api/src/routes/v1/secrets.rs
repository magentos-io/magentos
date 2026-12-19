//! `/v1/{organizations|users|projects|repositories}/{id}/secrets` handlers.
//!
//! The values go to the vault and never come back: listings show names. Every
//! vault call happens outside the storage transaction, the vault first, so a
//! secret the database knows always has its value, and a deleted one is never
//! served.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{FromRequestParts, Path, Query, State},
    http::request::Parts,
    response::IntoResponse,
};
use magentos_contracts::{
    EnvironmentName, EnvironmentQuery, ListSecretsResponse, OrganizationId, ProjectId,
    RepositoryId, SecretName, SecretScope, SetSecretRequest, UserId, validate_set_secret,
};
use magentos_storage::SecretKey;
use uuid::Uuid;

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// The scope a route names, from its `organization_id`, `user_id`,
/// `project_id`, or `repository_id`, and the secret's `name` when it names one.
pub(crate) struct ScopePath {
    scope: SecretScope,
    name: Option<String>,
    revision: Option<String>,
    link: Option<String>,
}

impl<S: Send + Sync> FromRequestParts<S> for ScopePath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(mut params) = Path::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .map_err(ApiError::validation)?;
        let id = |value: String| Uuid::parse_str(&value).map_err(ApiError::validation);
        let scope = if let Some(value) = params.remove("organization_id") {
            SecretScope::Organization(OrganizationId(id(value)?))
        } else if let Some(value) = params.remove("user_id") {
            SecretScope::Owner(UserId(id(value)?))
        } else if let Some(value) = params.remove("project_id") {
            SecretScope::Project(ProjectId(id(value)?))
        } else if let Some(value) = params.remove("repository_id") {
            SecretScope::Repository(RepositoryId(id(value)?))
        } else {
            return Err(ApiError::validation("the route names no secret scope"));
        };
        Ok(Self {
            scope,
            name: params.remove("name"),
            revision: params.remove("revision"),
            link: params.remove("link_id"),
        })
    }
}

impl ScopePath {
    /// The scope the route names.
    pub(crate) fn scope(&self) -> SecretScope {
        self.scope
    }

    /// The route's `name` as a secret or variable name.
    pub(crate) fn secret_name(&mut self) -> Result<SecretName, ApiError> {
        self.name()
    }

    /// The route's `link_id` as a sync link identifier.
    pub(crate) fn sync_link(&mut self) -> Result<magentos_contracts::SyncLinkId, ApiError> {
        self.link
            .take()
            .and_then(|value| Uuid::parse_str(&value).ok())
            .map(magentos_contracts::SyncLinkId)
            .ok_or_else(|| ApiError::validation("a sync link identifier is a UUID"))
    }

    /// The route's `revision` as a number.
    pub(crate) fn revision(&mut self) -> Result<i64, ApiError> {
        self.revision
            .take()
            .unwrap_or_default()
            .parse::<i64>()
            .ok()
            .filter(|revision| *revision > 0)
            .ok_or_else(|| ApiError::validation("a revision is a positive number"))
    }

    /// The route's `name` as an environment name.
    pub(crate) fn environment(&mut self) -> Result<EnvironmentName, ApiError> {
        EnvironmentName::new(self.name.take().unwrap_or_default()).map_err(ApiError::validation)
    }

    fn name(&mut self) -> Result<SecretName, ApiError> {
        SecretName::new(self.name.take().unwrap_or_default()).map_err(ApiError::validation)
    }
}

/// Lists a scope's secrets, without values.
pub(crate) async fn list(
    State(state): State<AppState>,
    path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    state.secret_store()?;
    Ok(Json(ListSecretsResponse {
        secrets: state.store.list_secrets(path.scope).await?,
    }))
}

/// Sets a secret's value and exposure.
pub(crate) async fn set(
    State(state): State<AppState>,
    mut path: ScopePath,
    Query(EnvironmentQuery { environment }): Query<EnvironmentQuery>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SetSecretRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.name()?;
    validate_set_secret(&request).map_err(ApiError::validation)?;
    let vault = state.secret_store()?;
    let scope = path.scope;
    if let Some(replay) = state
        .store
        .stored_secret_set(
            scope,
            environment.as_ref(),
            &name,
            request.exposure,
            &idempotency_key,
        )
        .await?
    {
        return Ok(Json(replay));
    }
    state.store.ensure_secret_scope(scope).await?;
    let version = vault
        .write(scope, environment.as_ref(), &name, &request.value)
        .await?;
    Ok(Json(
        state
            .store
            .set_secret(
                SecretKey {
                    scope,
                    environment,
                    name,
                },
                request.exposure,
                version,
                actor,
                &idempotency_key,
            )
            .await?,
    ))
}

/// Deletes a secret: every version of its value, then its record.
pub(crate) async fn delete(
    State(state): State<AppState>,
    mut path: ScopePath,
    Query(EnvironmentQuery { environment }): Query<EnvironmentQuery>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let name = path.name()?;
    let vault = state.secret_store()?;
    let scope = path.scope;
    if let Some(replay) = state
        .store
        .stored_secret_delete(scope, environment.as_ref(), &name, &idempotency_key)
        .await?
    {
        return Ok(Json(replay));
    }
    vault.delete(scope, environment.as_ref(), &name).await?;
    Ok(Json(
        state
            .store
            .delete_secret(scope, environment, name, actor, &idempotency_key)
            .await?,
    ))
}

/// Deletes from the vault the value of every secret a forced delete of
/// `scope` removes, before the delete removes their records. Without a
/// vault, there is nothing to purge.
pub(crate) async fn purge(state: &AppState, scope: SecretScope) -> Result<(), ApiError> {
    let secrets = state.store.secrets_under(scope).await?;
    if secrets.is_empty() {
        return Ok(());
    }
    let Some(vault) = &state.secrets else {
        tracing::warn!(
            count = secrets.len(),
            "no secret store is configured: the values of the deleted secrets stay in the vault"
        );
        return Ok(());
    };
    for secret in secrets {
        vault
            .delete(secret.scope, secret.environment.as_ref(), &secret.name)
            .await?;
    }
    Ok(())
}
