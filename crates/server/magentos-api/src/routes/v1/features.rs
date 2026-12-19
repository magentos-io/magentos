//! `POST /v1/features/materialize` handler.

use axum::extract::Path;
use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{AnswerDecisionRequest, MaterializeFeatureRequest, capability};

use crate::{
    auth::{Caller, CallerGrants},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// Turns an approved feature brief into a root task with its subtasks. The
/// caller needs `io.magentos.task.create` on the repository.
pub(crate) async fn materialize(
    State(state): State<AppState>,
    grants: CallerGrants,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<MaterializeFeatureRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let location = state
        .store
        .repository_location(request.repository_id)
        .await?;
    grants.require(capability::TASK_CREATE, location)?;
    let response = state
        .store
        .materialize_feature(&caller, request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(response)))
}

/// `POST /features/{name}/answer`: a person answers one decision of a brief.
pub(crate) async fn answer(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<AnswerDecisionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .answer_decision(&caller, &name, request, &idempotency_key)
            .await?,
    ))
}
