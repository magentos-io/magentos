//! Roles and role bindings (`docs/AUTHORIZATION.md`).
//!
//! Custom roles are the deployment's: the route policy lets only whoever
//! holds `io.magentos.role.manage` on it define them. A binding is checked on
//! its scope, and its giver must hold every permission it gives there
//! (`Grants::may_give`).

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    CreateRoleBindingRequest, CreateRoleRequest, ListRoleBindingsQuery, ListRoleBindingsResponse,
    ListRolesResponse, RoleBindingId, RoleId, UpdateRoleRequest, capability, validate_create_role,
    validate_create_role_binding, validate_list_limit, validate_update_role,
};

use crate::{
    auth::{ActingUser, CallerGrants},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// `GET /v1/roles`: every role, predefined first, with its permissions.
pub(crate) async fn list(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListRolesResponse {
        roles: state.store.list_roles().await?,
    }))
}

/// `GET /v1/roles/{role_id}`: a custom role.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(role_id): Path<RoleId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_role(role_id).await?))
}

/// `POST /v1/roles`: defines a custom role.
pub(crate) async fn create(
    State(state): State<AppState>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateRoleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_role(&request).map_err(ApiError::validation)?;
    let role = state
        .store
        .create_role(request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(role)))
}

/// `PATCH /v1/roles/{role_id}`: renames a custom role, or changes what it
/// allows, for every binding of it.
pub(crate) async fn update(
    State(state): State<AppState>,
    Path(role_id): Path<RoleId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateRoleRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_update_role(&request).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .update_role(role_id, request, actor, &idempotency_key)
            .await?,
    ))
}

/// `DELETE /v1/roles/{role_id}`: deletes a custom role no binding gives.
pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(role_id): Path<RoleId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .delete_role(role_id, actor, &idempotency_key)
            .await?,
    ))
}

/// `GET /v1/role-bindings`: bindings, narrowed by the query. Those on an
/// agent show only to whoever holds a role on it or sees other people's
/// agents there.
pub(crate) async fn list_bindings(
    State(state): State<AppState>,
    CallerGrants(grants): CallerGrants,
    query: Result<Query<ListRoleBindingsQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    let agents = grants.agent_reach(capability::CATALOG_READ, capability::AGENT_READ_ANY);
    Ok(Json(ListRoleBindingsResponse {
        bindings: state.store.list_role_bindings(&query, &agents).await?,
    }))
}

/// `POST /v1/role-bindings`: gives a role on an organization, a project, or
/// an agent someone registered.
pub(crate) async fn create_binding(
    State(state): State<AppState>,
    CallerGrants(grants): CallerGrants,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateRoleBindingRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_role_binding(&request).map_err(ApiError::validation)?;
    let location = state.store.binding_scope_location(&request).await?;
    match location {
        // As everywhere else, an unknown scope is refused like one the
        // caller may not reach, unless they could give roles anywhere.
        None if !grants.allows_everywhere(capability::ROLE_MANAGE) => {
            return Err(ApiError::Forbidden(format!(
                "no role you hold allows {} here",
                capability::ROLE_MANAGE
            )));
        }
        None => {}
        Some(location) => {
            let role = state.store.resolve_role(request.role).await?;
            grants.may_give(&role, location).map_err(|missing| {
                ApiError::Forbidden(if missing == capability::ROLE_MANAGE {
                    format!("no role you hold allows {missing} here")
                } else {
                    format!("you cannot give {missing}: no role you hold allows it here")
                })
            })?;
        }
    }
    let binding = state
        .store
        .create_role_binding(request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(binding)))
}

/// `DELETE /v1/role-bindings/{binding_id}`: takes back a role, which whoever
/// may give roles on its scope may do, whatever it allows.
pub(crate) async fn delete_binding(
    State(state): State<AppState>,
    Path(binding_id): Path<RoleBindingId>,
    grants: CallerGrants,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let location = state.store.role_binding_location(binding_id).await?;
    grants.require(capability::ROLE_MANAGE, location)?;
    Ok(Json(
        state
            .store
            .delete_role_binding(binding_id, actor, &idempotency_key)
            .await?,
    ))
}
