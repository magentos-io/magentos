//! HTTP server and route composition for the Magentos control plane.

mod actor;
mod auth;
mod error;
mod idempotency;
mod json;
mod routes;
mod state;

use std::net::SocketAddr;

pub use auth::MIN_OPERATOR_TOKEN_LENGTH;
use auth::OperatorToken;

use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use routes::router;
use sqlx::postgres::PgPoolOptions;
use state::AppState;
use tower_http::{
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};

/// Starts the HTTP server after connecting to PostgreSQL and applying embedded
/// development migrations.
///
/// Production deployments should execute migrations through a controlled
/// pre-deployment Job before starting horizontally scaled API replicas.
///
/// `tracker_policy` decides which hosts tracker connections may target; use the
/// strict default except for local development. `operator_token` is the bearer
/// token that authorizes operator requests; only its hash is kept.
pub async fn serve(
    database_url: &str,
    bind_address: SocketAddr,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    operator_token: &str,
) -> Result<(), sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;

    let state = AppState::with_policy(
        pool,
        secret_cipher,
        tracker_policy,
        OperatorToken::new(operator_token),
    );
    let app = router(state)
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(bind_address).await?;
    tracing::info!(%bind_address, "Magentos API listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("HTTP server must run until shutdown");

    Ok(())
}

async fn shutdown_signal() {
    tokio::signal::ctrl_c()
        .await
        .expect("failed to install Ctrl+C handler");
}
