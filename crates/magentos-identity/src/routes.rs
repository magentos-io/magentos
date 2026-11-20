//! The service's HTTP routes.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use magentos_auth_token::JWKS_PATH;

use crate::keys::KeyRing;

/// How long clients may cache the JWKS. Far below the publication lead of a
/// new key, so a cache never misses one.
const JWKS_MAX_AGE_SECONDS: u32 = 60;

/// What every handler shares.
#[derive(Clone)]
pub struct AppState {
    /// The signing keys.
    pub keys: Arc<KeyRing>,
}

/// Builds the service's routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(&format!("/{JWKS_PATH}"), get(jwks))
        .route("/healthz", get(health))
        .with_state(state)
}

/// The public keys that verify access tokens.
async fn jwks(State(state): State<AppState>) -> Response {
    (
        [(
            header::CACHE_CONTROL,
            format!("public, max-age={JWKS_MAX_AGE_SECONDS}"),
        )],
        Json(state.keys.jwks().await),
    )
        .into_response()
}

async fn health() -> &'static str {
    "ok"
}
