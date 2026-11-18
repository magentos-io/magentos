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
/// Health checks stay unauthenticated; every `/v1` route requires a token, and
/// the Git proxy's `/git` routes authenticate Git clients on their own.
///
/// With the `console` feature, every path no route matches is answered by the
/// web console.
pub(crate) fn router(state: AppState) -> Router {
    let router = Router::new()
        .route("/healthz", get(health::health))
        .route("/readyz", get(health::ready))
        .nest("/v1", v1::router(state.clone()))
        .merge(crate::git::router());
    #[cfg(feature = "console")]
    let router = router.fallback(crate::console::serve);
    router.with_state(state)
}
