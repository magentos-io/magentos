//! MCP adapter that lets coding agents drive Magentos over stdio or Streamable HTTP.
//!
//! The server is a thin translation layer: every tool calls one agent route of
//! the HTTP API with the agent's own token, and every rule stays in the API.
//! On stdio, configuration comes only from the environment (see [`config`]) and
//! standard output carries only MCP messages; logs go to standard error. Over
//! HTTP each request brings its own agent token (see [`streamable_http`]).

pub mod config;
pub mod guidance;
pub mod schema;
pub mod streamable_http;
pub mod tools;

use rmcp::ServiceExt;
use tracing_subscriber::EnvFilter;

pub use config::{Config, ConfigError};
pub use magentos_client::{ApiClient, ApiError};
pub use streamable_http::{HttpConfig, HttpConfigError, SignInConfig, serve_http};
pub use tools::MagentosTools;

/// Log filter used when `RUST_LOG` is unset.
///
/// `rmcp` logs whole requests and results at `debug`. That would copy task
/// data into the client's logs, and a client that never reads standard error
/// would block the server once the pipe fills, so it stays at `warn`.
pub const DEFAULT_LOG_FILTER: &str = "info,rmcp=warn";

/// Sends logs to standard error, which MCP clients keep apart from the protocol.
pub fn init_logging() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| DEFAULT_LOG_FILTER.into()),
        )
        .init();
}

/// Serves the tools over standard input and output until the client disconnects.
pub async fn serve_stdio(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let api = config.api_client()?;
    tracing::info!(api = %config.api_url, "Magentos MCP server starting on stdio");
    let running = MagentosTools::new(api)
        .serve(rmcp::transport::stdio())
        .await?;
    running.waiting().await?;
    Ok(())
}
