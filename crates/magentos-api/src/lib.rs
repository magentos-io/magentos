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

use axum::Router;
use magentos_domain::BaseUrlPolicy;
use magentos_storage::{SecretCipher, Store};
use magentos_worker::{Worker, WorkerSettings, shutdown_on_signal};
use routes::router;
use sqlx::{PgPool, postgres::PgPoolOptions};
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
///
/// With `worker` settings, the outbox worker also runs in this process, on
/// the same pool, for deployments without a separate `magentos-worker`. Ctrl+C
/// or SIGTERM stops both: the server drains its requests, and the worker lets
/// its handlers in flight finish.
pub async fn serve(
    database_url: &str,
    bind_address: SocketAddr,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    operator_token: &str,
    worker: Option<WorkerSettings>,
) -> Result<(), sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;

    let shutdown = shutdown_on_signal();
    let worker = worker.map(|settings| {
        let worker = Worker::new(
            Store::with_secret_cipher(pool.clone(), secret_cipher.clone()),
            settings,
        );
        tracing::info!("the outbox worker runs in the API process");
        let shutdown = shutdown.clone();
        tokio::spawn(async move { worker.run(shutdown).await })
    });

    let app = app(pool, secret_cipher, tracker_policy, operator_token);
    let listener = tokio::net::TcpListener::bind(bind_address).await?;
    tracing::info!(%bind_address, "Magentos API listening");
    let mut server_shutdown = shutdown;
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = server_shutdown.wait_for(|stop| *stop).await;
        })
        .await
        .expect("HTTP server must run until shutdown");

    if let Some(worker) = worker
        && let Err(error) = worker.await
    {
        tracing::error!(%error, "the in-process worker stopped abnormally");
    }
    Ok(())
}

/// Builds the complete HTTP application over an already migrated pool.
///
/// [`serve`] uses this; tests of other adapters, such as the MCP server, use it
/// to run the real API in-process on a port of their choosing.
pub fn app(
    pool: PgPool,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    operator_token: &str,
) -> Router {
    let state = AppState::with_policy(
        pool,
        secret_cipher,
        tracker_policy,
        OperatorToken::new(operator_token),
    );
    router(state)
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(TraceLayer::new_for_http())
}
