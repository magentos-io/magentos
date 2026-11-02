//! Connection commands.

pub(crate) mod create;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Connection operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a provider or generic Git connection.
    Create(create::Args),
}

impl Command {
    /// Runs one connection operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
        }
    }
}
