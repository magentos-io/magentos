//! The identity service: who may act in Magentos, and the access tokens that
//! say so.
//!
//! It owns its own database, `magentos_identity`, and is the only service
//! that holds credentials. Every other service trusts its access tokens by
//! verifying them with `magentos-auth-token` against the keys it publishes at
//! `/identity/.well-known/jwks.json`.

pub mod accounts;
pub mod agents;
pub mod config;
pub mod connected;
pub mod db;
pub mod device;
mod error;
pub mod events;
pub mod import;
pub mod keys;
pub mod login;
pub mod oauth;
pub mod providers;
pub mod publish;
mod routes;
pub mod secrets;
pub mod service_keys;
pub mod sessions;
pub mod token;

use std::{sync::Arc, time::Duration};

use sqlx::{
    PgPool, Postgres,
    migrate::{MigrateDatabase, MigrateError},
    postgres::PgPoolOptions,
};
use thiserror::Error;
use tokio::sync::watch;
use tower_http::trace::TraceLayer;

pub use config::{ConfigError, IdentitySettings};
pub use routes::{AppState, PATH_PREFIX, router};

use crate::keys::{KeyError, KeyPolicy, KeyRing};

/// The schema of the `magentos_identity` database, embedded at compile time.
/// [`connect`] applies it, and tests apply it through
/// `#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../../migrations/identity");

/// How often each replica checks whether a signing key is due.
const ROTATION_INTERVAL: Duration = Duration::from_secs(60);

/// Why the service could not start or stopped.
#[derive(Debug, Error)]
pub enum RunError {
    /// The database could not be created, reached, or migrated.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// A migration failed.
    #[error("migrations: {0}")]
    Migrate(#[from] MigrateError),
    /// The signing keys could not be prepared.
    #[error("signing keys: {0}")]
    Keys(#[from] KeyError),
    /// The identity providers file is not usable.
    #[error("identity providers: {0}")]
    Providers(#[from] providers::ProvidersError),
    /// The HTTP server failed.
    #[error("server: {0}")]
    Io(#[from] std::io::Error),
}

/// Opens the identity database, creating it when it is missing and the role
/// may create one, so a fresh development setup needs no manual step, and
/// applies its migrations.
pub async fn connect(database_url: &str) -> Result<PgPool, RunError> {
    if !Postgres::database_exists(database_url).await? {
        tracing::info!("creating the identity database");
        Postgres::create_database(database_url).await?;
    }
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

/// Prepares the database and keys, then serves until `shutdown` turns `true`.
pub async fn run(
    settings: IdentitySettings,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), RunError> {
    let pool = connect(&settings.database_url).await?;
    let policy = KeyPolicy::new(settings.key_rotation, settings.access_token_ttl);
    let keys = Arc::new(KeyRing::load(pool.clone(), settings.secrets.clone(), policy).await?);
    let rotation = tokio::spawn(rotate_keys(keys.clone(), shutdown.clone()));
    let consumer = match settings.events.clone() {
        Some(events) => Some((
            tokio::spawn(events::consume(
                pool.clone(),
                events.clone(),
                shutdown.clone(),
            )),
            tokio::spawn(publish::publish(pool.clone(), events, shutdown.clone())),
        )),
        None => {
            tracing::warn!(
                "MAGENTOS_NATS_URL is unset: agents created from now on get no key, and the \
                 control plane does not learn of accounts, until it is set"
            );
            None
        }
    };

    let providers = providers::load(&pool, settings.providers_file.as_deref(), |variable| {
        std::env::var(variable).ok()
    })
    .await?;
    for provider in providers.list() {
        tracing::info!(provider = %provider.slug, issuer = %provider.config.issuer, "sign-in enabled");
    }
    match (
        settings.operator_token.is_some(),
        providers.list().is_empty(),
        settings.operator_recovery,
    ) {
        (false, _, _) => {}
        (true, true, _) => {
            tracing::warn!("the operator token is enabled until an identity provider is configured")
        }
        (true, false, false) => tracing::info!(
            "the operator token is disabled: people sign in through identity providers"
        ),
        (true, false, true) => tracing::error!(
            "MAGENTOS_OPERATOR_TOKEN_RECOVERY is on: the operator token works despite sign-in; \
             turn it off once access is recovered"
        ),
    }

    let state = AppState::new(
        pool,
        keys,
        settings.issuer.to_string(),
        settings.access_token_ttl,
        settings.operator_token.clone(),
    )
    .with_sign_in(providers, login::SignInPolicy::from_settings(&settings))
    .with_operator_recovery(settings.operator_recovery);
    let app = router(state).layer(TraceLayer::new_for_http());
    let listener = tokio::net::TcpListener::bind(settings.bind_address).await?;
    tracing::info!(
        bind_address = %settings.bind_address,
        issuer = %settings.issuer,
        "Magentos identity service listening"
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown.wait_for(|stop| *stop).await;
        })
        .await?;
    rotation.abort();
    if let Some((consumer, publisher)) = consumer {
        consumer.abort();
        publisher.abort();
    }
    Ok(())
}

/// Rotates the signing keys every [`ROTATION_INTERVAL`] until shutdown. A
/// failure is logged and retried: the current key goes on signing.
async fn rotate_keys(keys: Arc<KeyRing>, mut shutdown: watch::Receiver<bool>) {
    let mut interval = tokio::time::interval(ROTATION_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = keys.rotate().await {
                    tracing::error!(%error, "rotating the signing keys failed");
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}
