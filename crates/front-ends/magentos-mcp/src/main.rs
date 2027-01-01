use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use magentos_mcp::{
    Config, HttpConfig, SignInConfig, init_logging, serve_http, serve_stdio, streamable_http,
};
use url::Url;

/// MCP server for Magentos: the agent tools over stdio or Streamable HTTP.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// How clients connect.
    ///
    /// `stdio` serves one agent, the one whose token is in MAGENTOS_TOKEN.
    /// `http` serves many agents, each sending its own token in
    /// `Authorization: Bearer mag_...`; MAGENTOS_TOKEN is not used.
    #[arg(long, value_enum, default_value_t = Transport::Stdio)]
    transport: Transport,

    /// Address to listen on with `--transport http`. TLS ends at the ingress
    /// in front of it, so keep it on loopback unless one is.
    #[arg(long, default_value = streamable_http::DEFAULT_LISTEN)]
    listen: String,

    /// Host name clients use to reach an `--transport http` server, besides
    /// loopback, such as `mcp.example.com` (repeat or comma-separate it).
    #[arg(
        long = "allowed-host",
        env = "MAGENTOS_MCP_ALLOWED_HOSTS",
        value_delimiter = ','
    )]
    allowed_hosts: Vec<String>,

    /// The identity service's issuer, its public URL such as
    /// `https://example.com/identity` (the API's `MAGENTOS_IDENTITY_ISSUER`).
    /// With `--public-url`, clients may sign in through the browser instead
    /// of sending a `mag_` token.
    #[arg(long, env = "MAGENTOS_IDENTITY_ISSUER")]
    identity_issuer: Option<Url>,

    /// Where this server reads the identity service's keys, such as
    /// `http://identity:8085` inside a cluster, when the issuer's address is
    /// not reachable from here (the API's `MAGENTOS_IDENTITY_URL`).
    #[arg(long, env = "MAGENTOS_IDENTITY_URL")]
    identity_url: Option<Url>,

    /// Public URL of this endpoint, such as `https://mcp.example.com/mcp`.
    #[arg(long, env = "MAGENTOS_MCP_PUBLIC_URL")]
    public_url: Option<Url>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Transport {
    Stdio,
    Http,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    init_logging();
    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    match args.transport {
        Transport::Stdio => serve_stdio(Config::from_env()?).await,
        Transport::Http => {
            let mut config = HttpConfig::from_values(
                std::env::var(magentos_mcp::config::API_URL_VARIABLE)
                    .ok()
                    .as_deref(),
                &args.listen,
                args.allowed_hosts,
            )?;
            if args.identity_issuer.is_some() != args.public_url.is_some() {
                tracing::warn!(
                    "browser sign-in needs both MAGENTOS_IDENTITY_ISSUER and \
                     MAGENTOS_MCP_PUBLIC_URL; only agent tokens are accepted"
                );
            }
            if let (Some(issuer), Some(resource)) = (args.identity_issuer, args.public_url) {
                config = config.with_sign_in(SignInConfig {
                    issuer,
                    keys_url: args.identity_url,
                    resource,
                });
            }
            serve_http(config, shutdown_signal()).await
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
