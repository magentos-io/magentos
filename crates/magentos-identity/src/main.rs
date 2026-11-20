use std::process::ExitCode;

use magentos_identity::{IdentitySettings, connect, import::import_control_plane, run};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "magentos_identity=info,tower_http=info".into()),
        )
        .init();

    let settings = match IdentitySettings::from_env() {
        Ok(settings) => settings,
        Err(error) => {
            tracing::error!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [] => {}
        [command, flag, source] if command == "import" && flag == "--from" => {
            return import(&settings, source).await;
        }
        _ => {
            tracing::error!(
                "usage: magentos-identity [import --from <control plane DATABASE_URL>]"
            );
            return ExitCode::FAILURE;
        }
    }
    match run(settings, shutdown_on_signal()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the identity service stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Copies the control plane's agents and agent tokens, then exits.
async fn import(settings: &IdentitySettings, source: &str) -> ExitCode {
    let pool = match connect(&settings.database_url).await {
        Ok(pool) => pool,
        Err(error) => {
            tracing::error!("opening the identity database failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    match import_control_plane(&pool, source).await {
        Ok(imported) => {
            tracing::info!(
                agents = imported.agents,
                keys = imported.keys,
                users = imported.users,
                "imported the control plane's agents, agent keys, and users"
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!("the import failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// A receiver that turns `true` on Ctrl+C, or SIGTERM on Unix, which
/// `docker stop` and Kubernetes send.
fn shutdown_on_signal() -> watch::Receiver<bool> {
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(async move {
        let interrupt = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        #[cfg(unix)]
        let terminate = async {
            if let Ok(mut signal) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                signal.recv().await;
            }
        };
        #[cfg(not(unix))]
        let terminate = std::future::pending::<()>();
        tokio::select! {
            () = interrupt => {}
            () = terminate => {}
        }
        let _ = stop.send(true);
    });
    stopped
}
