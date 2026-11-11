use std::{env, error::Error, process::ExitCode};

use clap::Parser;
use magentos_domain::BaseUrlPolicy;
use magentos_providers::GitHostRegistry;
use magentos_storage::{SecretCipher, Store};
use magentos_worker::{
    Worker, WorkerSettings, init_logging, integration_handlers, shutdown_on_signal,
};
use sqlx::postgres::PgPoolOptions;

/// Drains the Magentos outbox: the work Magentos does after a request commits.
#[derive(Parser)]
#[command(name = "magentos-worker", version)]
struct Arguments {
    /// Handle every due row once, then exit, instead of polling until stopped.
    #[arg(long)]
    once: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    let arguments = Arguments::parse();
    init_logging();
    match run(arguments).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the worker stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(arguments: Arguments) -> Result<(), Box<dyn Error>> {
    let database_url = env::var("DATABASE_URL").map_err(|_| "DATABASE_URL must be set")?;
    // Handlers decrypt connection credentials, so the worker needs the API's
    // root key. It must be the same key, and it must never change.
    let secret_cipher = env::var("MAGENTOS_SECRET_KEY")
        .ok()
        .and_then(|secret_key| {
            let version =
                env::var("MAGENTOS_SECRET_KEY_VERSION").unwrap_or_else(|_| "v1".to_owned());
            SecretCipher::from_base64(&secret_key, version).ok()
        })
        .ok_or("MAGENTOS_SECRET_KEY must be a base64-encoded 32-byte root key")?;
    let settings = WorkerSettings::from_env()?;

    let pool = PgPoolOptions::new()
        .max_connections(settings.concurrency.saturating_add(2))
        .connect(&database_url)
        .await?;
    // Same embedded development migrations as the API; sqlx serializes
    // concurrent runs with an advisory lock.
    sqlx::migrate!("../../migrations").run(&pool).await?;

    // The same switch as the API's, for a Git host on a private network.
    let policy = BaseUrlPolicy {
        allow_private_hosts: env::var("MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS")
            .is_ok_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true")),
    };
    let store = Store::with_secret_cipher(pool, secret_cipher);
    let worker = integration_handlers(store.clone(), GitHostRegistry::with_builtin(policy))
        .into_iter()
        .fold(Worker::new(store, settings), Worker::with_handler);
    if arguments.once {
        let report = worker.drain().await?;
        tracing::info!(?report, "outbox drained");
    } else {
        worker.run(shutdown_on_signal()).await;
    }
    Ok(())
}
