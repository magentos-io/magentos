//! Force-gated deletion handlers for public resources.

use axum::{
    Json,
    extract::{Path, Query, State},
    response::IntoResponse,
};
use magentos_contracts::{
    ConnectionId, GroupId, OrganizationId, ProjectId, RepositoryId, ResourceKind, SecretScope,
    TaskId, UserId,
};
use serde::Deserialize;
use uuid::Uuid;

use super::secrets;
use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Optional force flag for deletion.
#[derive(Deserialize)]
pub(crate) struct DeleteQuery {
    /// Remove or detach dependent records rather than rejecting the request.
    #[serde(default)]
    force: bool,
}

pub(crate) async fn organization(
    State(state): State<AppState>,
    Path(id): Path<OrganizationId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    if query.force {
        secrets::purge(&state, SecretScope::Organization(id)).await?;
    }
    Ok(Json(
        state
            .store
            .delete_organization(id, query.force, &key)
            .await?,
    ))
}

pub(crate) async fn user(
    State(state): State<AppState>,
    Path(id): Path<UserId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    if query.force {
        secrets::purge(&state, SecretScope::Owner(id)).await?;
    }
    Ok(Json(state.store.delete_user(id, query.force, &key).await?))
}

pub(crate) async fn project(
    State(state): State<AppState>,
    Path(id): Path<ProjectId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    if query.force {
        secrets::purge(&state, SecretScope::Project(id)).await?;
    }
    Ok(Json(
        state.store.delete_project(id, query.force, &key).await?,
    ))
}

pub(crate) async fn repository(
    State(state): State<AppState>,
    Path(id): Path<RepositoryId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    if query.force {
        secrets::purge(&state, SecretScope::Repository(id)).await?;
    }
    Ok(Json(
        state.store.delete_repository(id, query.force, &key).await?,
    ))
}

pub(crate) async fn connection(
    State(state): State<AppState>,
    Path(id): Path<ConnectionId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.store.delete_connection(id, query.force, &key).await?,
    ))
}

pub(crate) async fn task(
    State(state): State<AppState>,
    Path(id): Path<TaskId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.delete_task(id, query.force, &key).await?))
}

pub(crate) async fn group(
    State(state): State<AppState>,
    Path(id): Path<GroupId>,
    Query(query): Query<DeleteQuery>,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.delete_group(id, query.force, &key).await?))
}

/// Returns an ownership-context tree rooted at the requested public resource.
pub(crate) async fn tree(
    State(state): State<AppState>,
    Path((resource, id)): Path<(ResourceKind, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.resource_tree(resource, id).await?))
}
