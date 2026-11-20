//! The identity service: who may act in Magentos, and the access tokens that
//! say so.
//!
//! It owns its own database, `magentos_identity`, and is the only service
//! that holds credentials. Every other service trusts its access tokens by
//! verifying them with `magentos-auth-token` against the keys it publishes at
//! `/.well-known/jwks.json`.

pub mod config;
mod db;
pub mod keys;
mod routes;
pub mod secrets;

use std::{sync::Arc, time::Duration};

use sqlx::{
    Postgres,
    migrate::{MigrateDatabase, MigrateError},
    postgres::PgPoolOptions,
};
use thiserror::Error;
use tokio::sync::watch;
use tower_http::trace::TraceLayer;

pub use config::{ConfigError, IdentitySettings};
pub use routes::{AppState, router};

use crate::keys::{KeyError, KeyPolicy, KeyRing};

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
    /// The HTTP server failed.
    #[error("server: {0}")]
    Io(#[from] std::io::Error),
}

/// Prepares the database and keys, then serves until `shutdown` turns `true`.
///
/// A missing database is created, when the role may create one, so a fresh
/// development setup needs no manual step.
pub async fn run(
    settings: IdentitySettings,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), RunError> {
    if !Postgres::database_exists(&settings.database_url).await? {
        tracing::info!("creating the identity database");
        Postgres::create_database(&settings.database_url).await?;
    }
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&settings.database_url)
        .await?;
    sqlx::migrate!("../../migrations/identity")
        .run(&pool)
        .await?;

    let policy = KeyPolicy::new(settings.key_rotation, settings.access_token_ttl);
    let keys = Arc::new(KeyRing::load(pool, settings.secrets.clone(), policy).await?);
    let rotation = tokio::spawn(rotate_keys(keys.clone(), shutdown.clone()));

    let app = router(AppState { keys }).layer(TraceLayer::new_for_http());
    let listener = tokio::net::TcpListener::bind(settings.bind_address).await?;
    tracing::info!(
        bind_address = %settings.bind_address,
        issuer = %settings.public_url,
        "Magentos identity service listening"
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown.wait_for(|stop| *stop).await;
        })
        .await?;
    rotation.abort();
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
