//! `/v1/projects/{project_id}/placement-policy`: how the project's ready tasks
//! are matched to runner slots.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{PlacementPolicy, ProjectId, validate_placement_policy};

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `GET`: the latest policy, or the defaults as version 0.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_placement_policy(project_id).await?))
}

/// `PUT`: sets the policy, as a new version unless it equals the latest.
pub(crate) async fn set(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(policy): ApiJson<PlacementPolicy>,
) -> Result<impl IntoResponse, ApiError> {
    validate_placement_policy(&policy).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .set_placement_policy(project_id, policy, actor, &idempotency_key)
            .await?,
    ))
}
