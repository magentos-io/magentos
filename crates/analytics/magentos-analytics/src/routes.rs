//! The HTTP API, under [`PATH_PREFIX`], which the control plane's API
//! forwards to this service unchanged.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{FromRef, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
};
use magentos_auth_token::Authenticator;
use sqlx::PgPool;

use crate::{auth::Caller, error::AnalyticsError, freshness};

/// Every route starts with it.
pub const PATH_PREFIX: &str = "/analytics";

/// What the handlers share.
#[derive(Clone)]
pub struct AppState {
    /// The analytics database.
    pub pool: PgPool,
    /// Checks callers' tokens.
    pub authenticator: Arc<Authenticator>,
}

impl FromRef<AppState> for Arc<Authenticator> {
    fn from_ref(state: &AppState) -> Self {
        state.authenticator.clone()
    }
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(&format!("{PATH_PREFIX}/healthz"), get(healthz))
        .route(&format!("{PATH_PREFIX}/readyz"), get(readyz))
        .route(&format!("{PATH_PREFIX}/v1/freshness"), get(freshness))
        .with_state(state)
}

/// Alive: the process answers.
async fn healthz() -> impl IntoResponse {
    StatusCode::NO_CONTENT
}

/// Ready: the database answers too.
async fn readyz(State(state): State<AppState>) -> impl IntoResponse {
    match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => StatusCode::NO_CONTENT,
        Err(error) => {
            tracing::warn!(%error, "the analytics database is unreachable");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

/// How current the facts are.
async fn freshness(
    State(state): State<AppState>,
    _caller: Caller,
) -> Result<impl IntoResponse, AnalyticsError> {
    Ok(Json(freshness::current(&state.pool).await?))
}
