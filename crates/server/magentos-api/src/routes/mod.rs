//! HTTP route registration.

mod health;
#[cfg(test)]
mod tests;
mod v1;

use axum::{
    Router,
    routing::{any, get},
};

use crate::state::AppState;

/// Operator token of the in-process test apps, which their test identity
/// service exchanges for operator access tokens.
#[cfg(test)]
pub(crate) const TEST_OPERATOR_TOKEN: &str = "test-operator-token-0123456789abcdef";

/// The identity service of the in-process test apps, shared by every test.
#[cfg(test)]
pub(crate) fn test_identity() -> std::sync::Arc<magentos_auth_token::testing::TestIssuer> {
    use std::sync::{Arc, LazyLock};

    use magentos_auth_token::testing::TestIssuer;

    static IDENTITY: LazyLock<Arc<TestIssuer>> = LazyLock::new(|| {
        let identity = TestIssuer::new();
        identity.accept_operator_credential(TEST_OPERATOR_TOKEN);
        identity
    });
    IDENTITY.clone()
}

/// Builds the HTTP API by composing health and versioned route modules.
///
/// Health checks stay unauthenticated; every `/v1` route requires a token, the
/// Git proxy's `/git` routes authenticate Git clients on their own, and
/// `/identity` is forwarded to the identity service, which does the same.
///
/// With the `console` feature, every path no route matches is answered by the
/// web console.
pub(crate) fn router(state: AppState) -> Router {
    let router = Router::new()
        .route("/healthz", get(health::health))
        .route("/readyz", get(health::ready))
        .nest("/v1", v1::router(state.clone()))
        .route("/identity/{*path}", any(crate::proxy::identity))
        .route(
            "/.well-known/oauth-authorization-server/identity",
            get(crate::proxy::identity_discovery),
        )
        .route(
            "/.well-known/openid-configuration/identity",
            get(crate::proxy::identity_discovery),
        )
        .route("/analytics/{*path}", any(crate::proxy::analytics))
        .merge(crate::git::router());
    #[cfg(feature = "console")]
    let router = router.fallback(crate::console::serve);
    router.with_state(state)
}
