//! Handlers that organise the catalog: renames, and moving groups, projects,
//! and repositories.
//!
//! A project or repository move has a `GET` preview listing what it would
//! detach or what blocks it; the `POST` refuses with `409` while anything
//! blocks it, or while it would detach something and `force` is unset.

use axum::{
    Json,
    extract::{Path, Query, State},
    response::IntoResponse,
};
use magentos_contracts::{
    ConnectionId, GroupId, MoveGroupRequest, MoveProjectQuery, MoveProjectRequest,
    MoveRepositoryQuery, MoveRepositoryRequest, OrganizationId, ProjectId, RenameRequest,
    RepositoryId, UserId,
};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `PATCH /v1/organizations/{organization_id}`: renames an organisation.
pub(crate) async fn rename_organization(
    State(state): State<AppState>,
    Path(id): Path<OrganizationId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<RenameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .rename_organization(id, request, actor, &key)
            .await?,
    ))
}

/// `PATCH /v1/users/{user_id}`: renames a user.
pub(crate) async fn rename_user(
    State(state): State<AppState>,
    Path(id): Path<UserId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<RenameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.store.rename_user(id, request, actor, &key).await?,
    ))
}

/// `PATCH /v1/groups/{group_id}`: renames a group.
pub(crate) async fn rename_group(
    State(state): State<AppState>,
    Path(id): Path<GroupId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<RenameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.store.rename_group(id, request, actor, &key).await?,
    ))
}

/// `PATCH /v1/connections/{connection_id}`: renames a connection.
pub(crate) async fn rename_connection(
    State(state): State<AppState>,
    Path(id): Path<ConnectionId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<RenameRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .rename_connection(id, request, actor, &key)
            .await?,
    ))
}

/// `POST /v1/groups/{group_id}/move`: re-parents a group within its
/// organisation.
pub(crate) async fn move_group(
    State(state): State<AppState>,
    Path(id): Path<GroupId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<MoveGroupRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.store.move_group(id, request, actor, &key).await?,
    ))
}

/// `GET /v1/projects/{project_id}/move`: what moving the project would do.
pub(crate) async fn preview_project_move(
    State(state): State<AppState>,
    Path(id): Path<ProjectId>,
    Query(query): Query<MoveProjectQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let owner = query.owner().map_err(ApiError::validation)?;
    Ok(Json(state.store.preview_project_move(id, &owner).await?))
}

/// `POST /v1/projects/{project_id}/move`: moves a project to another owner.
pub(crate) async fn move_project(
    State(state): State<AppState>,
    Path(id): Path<ProjectId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<MoveProjectRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.store.move_project(id, request, actor, &key).await?,
    ))
}

/// `GET /v1/repositories/{repository_id}/move`: what moving the repository
/// would do.
pub(crate) async fn preview_repository_move(
    State(state): State<AppState>,
    Path(id): Path<RepositoryId>,
    Query(query): Query<MoveRepositoryQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .preview_repository_move(id, query.project_id)
            .await?,
    ))
}

/// `POST /v1/repositories/{repository_id}/move`: moves a repository to
/// another project.
pub(crate) async fn move_repository(
    State(state): State<AppState>,
    Path(id): Path<RepositoryId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
    ApiJson(request): ApiJson<MoveRepositoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .move_repository(id, request, actor, &key)
            .await?,
    ))
}
