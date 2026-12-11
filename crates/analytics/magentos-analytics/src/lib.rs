//! The analytics service: metrics over what happens in Magentos, cut by
//! dimensions over time, and estimates made from them.
//!
//! It owns its own database, `magentos_analytics`, and learns everything from
//! events (docs/adr/0001, 0002): the control plane's from NATS, and later the
//! runners' reports. It never reads another service's database, and every
//! other service works without it.

pub mod alerts;
pub mod auth;
pub mod bi;
pub mod config;
pub mod contract;
pub mod db;
pub mod defined;
pub mod engine;
mod error;
pub mod estimates;
pub mod exports;
pub mod freshness;
pub mod ingest;
pub mod live;
pub mod otlp;
pub mod outbox;
pub mod pipeline;
pub mod pricing;
pub mod projection;
pub mod projections;
pub mod rollups;
mod routes;
pub mod runtime;
pub mod semantic;
pub mod sources;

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
pub use pipeline::Pipeline;
pub use projection::Projection;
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
    /// A projection could not be rebuilt.
    #[error("projections: {0}")]
    Projection(#[from] projection::ProjectionError),
    /// A metric definition is refused.
    #[error("metrics: {0}")]
    Metrics(#[from] semantic::DefinitionError),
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
    let pipeline = Pipeline::new(pool.clone(), projections());
    let rebuilt = runtime::prepare(&pool, pipeline.projections()).await?;
    pricing::install(&pool).await?;
    if !rebuilt.is_empty() {
        tracing::info!(?rebuilt, "rebuilt projections whose version changed");
    }
    let ingestion = match settings.events.clone() {
        Some(events) => Some(tokio::spawn(sources::nats::consume(
            pipeline,
            events,
            shutdown.clone(),
        ))),
        None => {
            tracing::warn!("MAGENTOS_NATS_URL is unset: no event is ingested until it is set");
            None
        }
    };
    let rollups = tokio::spawn(rollups::maintain(
        pool.clone(),
        settings.rollup_interval,
        shutdown.clone(),
    ));
    let publisher = settings
        .events
        .clone()
        .map(|events| tokio::spawn(outbox::publish(pool.clone(), events, shutdown.clone())));
    let catalog = match &settings.metrics_dir {
        Some(directory) => semantic::Catalog::with_directory(directory)?,
        None => semantic::Catalog::built_in(),
    };
    let pruning = tokio::spawn(otlp::maintain(
        pool.clone(),
        settings.point_retention,
        shutdown.clone(),
    ));
    let exporting = match &settings.exports {
        Some(exports) => match exports::Exporter::new(pool.clone(), exports) {
            Ok(exporter) => Some(tokio::spawn(exports::maintain(exporter, shutdown.clone()))),
            Err(error) => {
                tracing::error!(%error, "exports are off: their location cannot be used");
                None
            }
        },
        None => None,
    };
    let live = live::LiveFeed::new(pool.clone(), shutdown.clone());
    let evaluation = tokio::spawn(alerts::maintain(
        alerts::Evaluator::new(pool.clone(), catalog.clone()),
        settings.evaluate_interval,
        Some(live.subscribe()),
        shutdown.clone(),
    ));
    let authenticator = Arc::new(Authenticator::for_identity(
        &settings.identity_url,
        &settings.identity_issuer,
    )?);
    let app = router(
        AppState::new(pool, authenticator)
            .with_catalog(catalog)
            .with_live(live),
    )
    .layer(TraceLayer::new_for_http());
    let listener = tokio::net::TcpListener::bind(settings.bind_address).await?;
    tracing::info!(bind_address = %settings.bind_address, "Magentos analytics service listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = shutdown.wait_for(|stop| *stop).await;
        })
        .await?;
    if let Some(ingestion) = ingestion {
        ingestion.abort();
    }
    if let Some(publisher) = publisher {
        publisher.abort();
    }
    rollups.abort();
    evaluation.abort();
    pruning.abort();
    if let Some(exporting) = exporting {
        exporting.abort();
    }
    Ok(())
}

/// Every projection the service runs.
pub fn projections() -> Vec<Arc<dyn Projection>> {
    projections::all()
}
