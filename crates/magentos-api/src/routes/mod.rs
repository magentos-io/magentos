//! HTTP route registration.

mod health;
#[cfg(test)]
mod tests;
mod v1;

use axum::{Router, routing::get};

use crate::state::AppState;

/// Operator token of the in-process test apps.
#[cfg(test)]
pub(crate) const TEST_OPERATOR_TOKEN: &str = "test-operator-token-0123456789abcdef";

/// Builds the HTTP API by composing health and versioned route modules.
///
/// Health checks stay unauthenticated; every `/v1` route requires a token.
pub(crate) fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(health::health))
        .route("/readyz", get(health::ready))
        .nest("/v1", v1::router(state.clone()))
        .with_state(state)
}
