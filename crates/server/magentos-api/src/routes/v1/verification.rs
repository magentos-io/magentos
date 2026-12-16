//! `/v1/verification/{scope}/{id}`: how many tests and reviews a change needs,
//! per organisation, project, or repository.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{GuardrailScope, ValidationError, VerificationSettings};
use magentos_domain::verification::Settings;
use uuid::Uuid;

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `GET`: the scope's latest settings, or the defaults as version 0.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path((scope, scope_id)): Path<(GuardrailScope, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .get_verification_settings(scope, scope_id)
            .await?,
    ))
}

/// `GET .../effective`: the settings in force once every wider scope's is
/// applied, with the scopes they come from.
pub(crate) async fn effective(
    State(state): State<AppState>,
    Path((scope, scope_id)): Path<(GuardrailScope, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.store.effective_verification(scope, scope_id).await?,
    ))
}

/// `PUT`: sets the scope's settings, as a new version unless they equal the
/// latest.
pub(crate) async fn set(
    State(state): State<AppState>,
    Path((scope, scope_id)): Path<(GuardrailScope, Uuid)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(settings): ApiJson<VerificationSettings>,
) -> Result<impl IntoResponse, ApiError> {
    Settings::from(settings).validate().map_err(|error| {
        ApiError::validation(ValidationError::InvalidVerification(error.to_string()))
    })?;
    Ok(Json(
        state
            .store
            .set_verification_settings(scope, scope_id, settings, actor, &idempotency_key)
            .await?,
    ))
}
