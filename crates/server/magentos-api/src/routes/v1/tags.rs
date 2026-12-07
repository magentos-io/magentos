//! `/v1/tags/{resource}/{id}` handlers.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{
    ListTagsResponse, ResourceKind, SetTagRequest, TagKey, TagSelector, TagTarget,
    validate_requirement_tag, validate_tag_value,
};
use uuid::Uuid;

use crate::{auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Parses an optional `tag` list filter.
pub(crate) fn selector(tag: Option<&str>) -> Result<Option<TagSelector>, ApiError> {
    tag.map(TagSelector::parse)
        .transpose()
        .map_err(ApiError::validation)
}

/// Lists the tags on one resource.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path((resource, id)): Path<(ResourceKind, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let target = TagTarget::new(resource, id).map_err(ApiError::validation)?;
    Ok(Json(ListTagsResponse {
        tags: state.store.list_tags(target).await?,
    }))
}

/// Sets one tag, replacing the value of an existing key.
pub(crate) async fn set(
    State(state): State<AppState>,
    Path((resource, id, key)): Path<(ResourceKind, Uuid, String)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<SetTagRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let target = TagTarget::new(resource, id).map_err(ApiError::validation)?;
    let key = TagKey::new(key).map_err(ApiError::validation)?;
    validate_tag_value(&request.value).map_err(ApiError::validation)?;
    if matches!(target, TagTarget::Task(_)) {
        validate_requirement_tag(key.as_str(), &request.value).map_err(ApiError::validation)?;
    }
    Ok(Json(
        state
            .store
            .set_tag(target, key, request.value, actor, &idempotency_key)
            .await?,
    ))
}

/// Removes one tag.
pub(crate) async fn remove(
    State(state): State<AppState>,
    Path((resource, id, key)): Path<(ResourceKind, Uuid, String)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let target = TagTarget::new(resource, id).map_err(ApiError::validation)?;
    let key = TagKey::new(key).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .remove_tag(target, key, actor, &idempotency_key)
            .await?,
    ))
}
