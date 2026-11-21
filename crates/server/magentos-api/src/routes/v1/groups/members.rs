//! `/v1/groups/{group_id}/members` handlers.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{
    GroupId, ListGroupMembersQuery, ListGroupMembersResponse, UserId, validate_list_limit,
};

use crate::{auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Lists a group's members, optionally including its nested groups.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(group_id): Path<GroupId>,
    query: Result<Query<ListGroupMembersQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_list_limit(query.limit).map_err(ApiError::validation)?;
    Ok(Json(ListGroupMembersResponse {
        members: state
            .store
            .list_group_members(group_id, query.include_descendants, query.limit)
            .await?,
    }))
}

/// Adds a user to a group.
pub(crate) async fn add(
    State(state): State<AppState>,
    Path((group_id, user_id)): Path<(GroupId, UserId)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .add_group_member(group_id, user_id, actor, &key)
            .await?,
    ))
}

/// Removes a user's direct membership of a group.
pub(crate) async fn remove(
    State(state): State<AppState>,
    Path((group_id, user_id)): Path<(GroupId, UserId)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .remove_group_member(group_id, user_id, actor, &key)
            .await?,
    ))
}
