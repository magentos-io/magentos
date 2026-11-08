use std::process::ExitCode;

use magentos_mcp::{Config, init_logging, serve_stdio};

#[tokio::main]
async fn main() -> ExitCode {
    init_logging();
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            tracing::error!("{error}");
            return ExitCode::FAILURE;
        }
    };
    match serve_stdio(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the MCP server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}
