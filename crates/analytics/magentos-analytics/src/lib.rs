//! The analytics service: metrics over what happens in Magentos, cut by
//! dimensions over time, and estimates made from them.
//!
//! It owns its own database, `magentos_analytics`, and learns everything from
//! events (docs/adr/0001, 0002): the control plane's from NATS, and later the
//! runners' reports. It never reads another service's database, and every
//! other service works without it.

pub mod auth;
pub mod config;
pub mod db;
mod error;
pub mod freshness;
mod routes;

use std::sync::Arc;

use magentos_auth_token::Authenticator;
use sqlx::{
    PgPool, Postgres,
    migrate::{MigrateDatabase, MigrateError},
    postgres::PgPoolOptions,
};
use thiserror::Error;
use tokio::sync::watch;
use tower_http::trace::TraceLayer;

pub use config::{AnalyticsSettings, ConfigError, EventSettings};
pub use error::AnalyticsError;
pub use routes::{AppState, PATH_PREFIX, router};

/// The schema of the `magentos_analytics` database, embedded at compile time.
/// [`connect`] applies it, and tests apply it through
/// `#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]`.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../../migrations/analytics");

/// Why the service could not start or stopped.
#[derive(Debug, Error)]
pub enum RunError {
    /// The database could not be created, reached, or migrated.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// A migration failed.
    #[error("migrations: {0}")]
    Migrate(#[from] MigrateError),
    /// The identity service's URL cannot be used.
    #[error("identity service URL: {0}")]
    IdentityUrl(#[from] url::ParseError),
    /// The HTTP server failed.
    #[error("server: {0}")]
    Io(#[from] std::io::Error),
}

/// Opens the analytics database, creating it when it is missing and the role
/// may create one, and applies its migrations.
pub async fn connect(database_url: &str) -> Result<PgPool, RunError> {
    if !Postgres::database_exists(database_url).await? {
        tracing::info!("creating the analytics database");
        Postgres::create_database(database_url).await?;
    }
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await?;
    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

/// Prepares the database, then serves until `shutdown` turns `true`.
pub async fn run(
    settings: AnalyticsSettings,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), RunError> {
    let pool = connect(&settings.database_url).await?;
    if settings.events.is_none() {
        tracing::warn!("MAGENTOS_NATS_URL is unset: no event is ingested until it is set");
    }
    let authenticator = Arc::new(Authenticator::for_identity(
        &settings.identity_url,
        &settings.identity_issuer,
    )?);
    let app = router(AppState {
        pool,
        authenticator,
    })
    .layer(TraceLayer::new_for_http());
    let listener = tokio::net::TcpListener::bind(settings.bind_address).await?;
    tracing::info!(bind_address = %settings.bind_address, "Magentos analytics service listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown.wait_for(|stop| *stop).await;
        })
        .await?;
    Ok(())
}
