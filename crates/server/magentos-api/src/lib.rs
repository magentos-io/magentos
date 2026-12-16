//! HTTP server and route composition for the Magentos control plane.

mod attempt_feed;
mod auth;
mod change_feed;
#[cfg(feature = "console")]
mod console;
mod cors;
mod error;
mod git;
mod idempotency;
mod json;
mod policy;
mod proxy;
mod routes;
mod state;

use std::{io, net::SocketAddr, sync::Arc};

use cors::cors_layer;
pub use cors::{InvalidOrigin, parse_allowed_origins};
pub use git::GitProxySettings;
pub use magentos_auth_token::Authenticator;

/// Runs a hook of the Git proxy's mirrors, as `magentos-api git-hook <hook>`,
/// and returns the exit code. `args` are the words after `git-hook`.
pub fn run_git_hook(args: &[String]) -> i32 {
    git::hook::run(args)
}

use axum::{Router, http::HeaderValue};
use magentos_domain::BaseUrlPolicy;
use magentos_providers::{GitHostRegistry, OpenBaoSettings, OpenBaoStore};
use magentos_storage::{SecretCipher, Store};
use magentos_worker::{WorkerConfig, deployment_workers, run_deployment, shutdown_on_signal};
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
/// strict default except for local development. `identity` says where the
/// identity service runs, which checks every bearer token, and is reached
/// through the API at `/identity`.
///
/// With a `worker` configuration, the outbox workers also run in this process,
/// on the same pool, for deployments without a separate `magentos-worker`:
/// change integration, and the event bus publisher when the bus is on. Ctrl+C
/// or SIGTERM stops both: the server ends its change log streams and drains
/// its requests, and the worker lets its handlers in flight finish.
///
/// Browsers on `cors_origins` (see [`parse_allowed_origins`]) may call the API.
///
/// With `git_proxy` settings, agents also clone, fetch, and push through
/// `/git/<repository_id>.git`.
///
/// With `shell`, operators are told they may open the web shell, which runs
/// as a service of its own.
///
/// With `secrets`, OpenBao keeps the values of scoped secrets, which the
/// agents holding a task's lease read.
///
/// With `analytics`, the analytics service's URL, `/analytics` is forwarded
/// to it; without, those routes answer that the deployment runs none.
#[expect(
    clippy::too_many_arguments,
    reason = "the server's settings, each read from its own environment variable by main"
)]
pub async fn serve(
    database_url: &str,
    bind_address: SocketAddr,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    identity: IdentitySettings,
    worker: Option<WorkerConfig>,
    cors_origins: Vec<HeaderValue>,
    git_proxy: Option<GitProxySettings>,
    shell: bool,
    secrets: Option<OpenBaoSettings>,
    analytics: Option<url::Url>,
) -> Result<(), sqlx::Error> {
    let git_mirrors = git_proxy
        .map(git_mirrors)
        .transpose()
        .map_err(sqlx::Error::Io)?;
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    magentos_storage::MIGRATOR.run(&pool).await?;

    let shutdown = shutdown_on_signal();
    let worker = match worker {
        Some(config) => {
            let store = Store::with_secret_cipher(pool.clone(), secret_cipher.clone());
            let workers = deployment_workers(
                store.clone(),
                GitHostRegistry::with_builtin(tracker_policy),
                &config,
            )
            .await
            .map_err(|error| sqlx::Error::Io(std::io::Error::other(error)))?;
            tracing::info!("the outbox workers run in the API process");
            let shutdown = shutdown.clone();
            Some(tokio::spawn(async move {
                run_deployment(store, workers, &config, shutdown).await;
            }))
        }
        None => None,
    };

    let authenticator = Authenticator::for_identity(&identity.url, &identity.issuer)
        .map_err(|error| sqlx::Error::Configuration(Box::new(error)))?;
    let state = AppState::with_policy(
        pool,
        secret_cipher,
        tracker_policy,
        Arc::new(authenticator),
        shutdown.clone(),
    )
    .with_identity_proxy(identity.url)
    .with_shell(shell);
    let state = match git_mirrors {
        Some(mirrors) => state.with_git_mirrors(mirrors),
        None => state,
    };
    let state = match analytics {
        Some(url) => state.with_analytics_proxy(url),
        None => state,
    };
    let state = match std::env::var("MAGENTOS_KITS_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        Some(dir) => state
            .with_kits_dir(std::path::PathBuf::from(dir.trim()))
            .map_err(|error| sqlx::Error::Configuration(error.into()))?,
        None => state,
    };
    let state = match secrets {
        Some(settings) => {
            let store = OpenBaoStore::new(settings)
                .map_err(|error| sqlx::Error::Configuration(Box::new(error)))?;
            state.with_secrets(Arc::new(store))
        }
        None => state,
    };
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

/// Where the identity service runs, and what its tokens carry as `iss`.
#[derive(Clone, Debug)]
pub struct IdentitySettings {
    /// Its base URL from the API, such as `http://identity:8085`: tokens are
    /// exchanged and keys fetched there, and `/identity` is forwarded there.
    pub url: url::Url,
    /// The `iss` of its tokens: its public URL followed by `/identity`.
    pub issuer: String,
}

/// Builds the HTTP application over an already migrated pool, without CORS.
///
/// Tests of other adapters, such as the MCP server, use it to run the real API
/// in-process on a port of their choosing, with a test identity service from
/// `magentos-auth-token`'s `testing` feature as `authenticator`. Nothing shuts
/// it down, so its change log streams end only when their clients leave. Must
/// be called inside a Tokio runtime.
pub fn app(
    pool: PgPool,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    authenticator: Arc<Authenticator>,
) -> Router {
    let state = AppState::with_policy(
        pool,
        secret_cipher,
        tracker_policy,
        authenticator,
        watch::channel(false).1,
    )
    .without_oauth_environment();
    compose(state, None)
}

/// [`app`] with the Git proxy enabled, for tests that drive a real Git client.
pub fn app_with_git_proxy(
    pool: PgPool,
    secret_cipher: SecretCipher,
    tracker_policy: BaseUrlPolicy,
    authenticator: Arc<Authenticator>,
    git_proxy: GitProxySettings,
) -> io::Result<Router> {
    let state = AppState::with_policy(
        pool,
        secret_cipher,
        tracker_policy,
        authenticator,
        watch::channel(false).1,
    )
    .without_oauth_environment()
    .with_git_mirrors(git_mirrors(git_proxy)?);
    Ok(compose(state, None))
}

fn git_mirrors(settings: GitProxySettings) -> io::Result<Arc<git::Mirrors>> {
    tracing::info!(mirror_dir = %settings.mirror_dir.display(), "the Git proxy is enabled");
    git::Mirrors::new(settings).map(Arc::new)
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
