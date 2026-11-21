use clap::Parser;
use magentos_cli::{Cli, CliError};

#[tokio::main]
async fn main() -> Result<(), CliError> {
    Cli::parse().run().await
}
