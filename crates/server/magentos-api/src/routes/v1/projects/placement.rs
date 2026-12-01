//! `/v1/projects/{project_id}/placement-policy`: how the project's ready tasks
//! are matched to runner slots.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header::AUTHORIZATION},
    response::IntoResponse,
};
use magentos_analytics_client::AnalyticsClient;
use magentos_contracts::{
    PlacementPolicy, ProjectId, SimulatePlacementRequest, validate_placement_policy,
};
use magentos_worker::placement;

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

/// `POST .../placement/simulate`: what the planner would reserve now, under
/// the request's policy or the project's own. Writes nothing. Estimates are
/// read from analytics under the caller's own token, when it is deployed.
pub(crate) async fn simulate(
    State(state): State<AppState>,
    Path(project_id): Path<ProjectId>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<SimulatePlacementRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(policy) = &request.policy {
        validate_placement_policy(policy).map_err(ApiError::validation)?;
    }
    let analytics = state.analytics_url.clone().and_then(|url| {
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(|token| AnalyticsClient::new(url, token.trim()))
    });
    Ok(Json(
        placement::simulate(
            &state.store,
            analytics.as_ref(),
            project_id,
            request.policy,
            request.seed.unwrap_or_else(placement::fresh_seed),
        )
        .await?,
    ))
}
