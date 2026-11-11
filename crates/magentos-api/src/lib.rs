//! HTTP server and route composition for the Magentos control plane.

mod actor;
mod auth;
mod change_feed;
#[cfg(feature = "console")]
mod console;
mod cors;
mod error;
mod idempotency;
mod json;
mod routes;
mod state;

use std::net::SocketAddr;

pub use auth::MIN_OPERATOR_TOKEN_LENGTH;
use auth::OperatorToken;
use cors::cors_layer;
pub use cors::{InvalidOrigin, parse_allowed_origins};

use axum::{Router, http::HeaderValue};
use magentos_domain::BaseUrlPolicy;
use magentos_providers::GitHostRegistry;
use magentos_storage::{SecretCipher, Store};
use magentos_worker::{Worker, WorkerSettings, integration_handlers, shutdown_on_signal};
use routes::router;
use sqlx::{PgPool, postgres::PgPoolOptions};
use state::AppState;
use tokio::sync::watch;
use tower_http::{
    cors::CorsLayer,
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
/// or SIGTERM stops both: the server ends its change log streams and drains
/// its requests, and the worker lets its handlers in flight finish.
///
/// Browsers on `cors_origins` (see [`parse_allowed_origins`]) may call the API.
pub async fn serve(
    database_url: &str,
    bind_address: SocketAddr,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    operator_token: &str,
    worker: Option<WorkerSettings>,
    cors_origins: Vec<HeaderValue>,
) -> Result<(), sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;

    let shutdown = shutdown_on_signal();
    let worker = worker.map(|settings| {
        let store = Store::with_secret_cipher(pool.clone(), secret_cipher.clone());
        let worker =
            integration_handlers(store.clone(), GitHostRegistry::with_builtin(tracker_policy))
                .into_iter()
                .fold(Worker::new(store, settings), Worker::with_handler);
        tracing::info!("the outbox worker runs in the API process");
        let shutdown = shutdown.clone();
        tokio::spawn(async move { worker.run(shutdown).await })
    });

    let state = AppState::with_policy(
        pool,
        secret_cipher,
        tracker_policy,
        OperatorToken::new(operator_token),
        shutdown.clone(),
    );
    let app = compose(state, cors_layer(cors_origins));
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

/// Builds the HTTP application over an already migrated pool, without CORS.
///
/// Tests of other adapters, such as the MCP server, use it to run the real API
/// in-process on a port of their choosing. Nothing shuts it down, so its change
/// log streams end only when their clients leave. Must be called inside a Tokio
/// runtime.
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
        watch::channel(false).1,
    );
    compose(state, None)
}

/// Wraps the routes in the layers every request passes through. CORS is
/// outermost, so that preflight requests are answered before authentication.
fn compose(state: AppState, cors: Option<CorsLayer>) -> Router {
    let app = router(state)
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(TraceLayer::new_for_http());
    match cors {
        Some(cors) => app.layer(cors),
        None => app,
    }
}
