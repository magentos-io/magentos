use std::{path::PathBuf, process::ExitCode, time::Duration};

use clap::Parser;
use magentos_shell::{
    ShellConfig,
    config::{DEFAULT_LISTEN, DEFAULT_MAX_SESSIONS, DEFAULT_PROGRAM},
    init_logging, serve,
};

/// The web shell: browser terminals running the Magentos command line.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Address to listen on. Put it behind the console's origin, such as the
    /// `web` container's nginx, rather than publishing it.
    #[arg(long, env = "MAGENTOS_SHELL_LISTEN", default_value = DEFAULT_LISTEN)]
    listen: String,

    /// The Magentos API, as sessions reach it.
    #[arg(long, env = "MAGENTOS_API_URL")]
    api_url: Option<String>,

    /// Sessions served at once.
    #[arg(long, env = "MAGENTOS_SHELL_MAX_SESSIONS", default_value_t = DEFAULT_MAX_SESSIONS)]
    max_sessions: usize,

    /// Seconds a session may go without input before it is closed.
    #[arg(long, env = "MAGENTOS_SHELL_IDLE_TIMEOUT_SECONDS", default_value_t = 30 * 60)]
    idle_timeout_seconds: u64,

    /// Browser origins that may open a session (repeat or comma-separate).
    /// Unset, the origin must match the host the browser connected to.
    #[arg(
        long = "allowed-origin",
        env = "MAGENTOS_SHELL_ALLOWED_ORIGINS",
        value_delimiter = ','
    )]
    allowed_origins: Vec<String>,

    /// Program each session runs.
    #[arg(long, env = "MAGENTOS_SHELL_PROGRAM", default_value = DEFAULT_PROGRAM)]
    program: PathBuf,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    init_logging();
    let config = match ShellConfig::from_values(
        args.api_url.as_deref(),
        &args.listen,
        args.max_sessions,
        Duration::from_secs(args.idle_timeout_seconds),
        args.allowed_origins,
        args.program,
    ) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!("{error}");
            return ExitCode::FAILURE;
        }
    };
    match serve(config, shutdown_signal()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Completes when the process is asked to stop: Ctrl-C, or SIGTERM from an
/// orchestrator.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("stopping");
}
