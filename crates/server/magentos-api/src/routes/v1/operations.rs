//! `/v1/reports/interventions` and `/v1/dead-letters` handlers: how often
//! the operator stepped in, and the deliveries the worker gave up on.

use axum::{
    Json,
    extract::{Path, Query, State},
    response::IntoResponse,
};
use magentos_contracts::{InterventionReportQuery, ListDeadLettersResponse, report_days};
use uuid::Uuid;

use crate::{auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Interventions per day against the changes merged.
pub(crate) async fn interventions(
    State(state): State<AppState>,
    Query(query): Query<InterventionReportQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let days = report_days(&query).map_err(ApiError::validation)?;
    Ok(Json(state.store.intervention_report(days).await?))
}

/// The deliveries the worker gave up on, newest first.
pub(crate) async fn dead_letters(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListDeadLettersResponse {
        dead_letters: state.store.dead_letters().await?,
    }))
}

/// Sends a dead letter back to the worker with a fresh set of attempts.
pub(crate) async fn retry(
    State(state): State<AppState>,
    Path(delivery_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .retry_dead_letter(delivery_id, actor, &idempotency_key)
            .await?,
    ))
}
