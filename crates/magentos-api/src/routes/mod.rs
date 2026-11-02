//! HTTP route registration.

mod health;
#[cfg(test)]
mod tests;
mod v1;

use axum::{Router, routing::get};

use crate::state::AppState;

/// Builds the HTTP API by composing health and versioned route modules.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(health::health))
        .route("/readyz", get(health::ready))
        .nest("/v1", v1::router())
}
