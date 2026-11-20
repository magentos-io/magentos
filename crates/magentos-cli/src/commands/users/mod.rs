//! User commands.

pub(crate) mod create;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// User operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a user.
    Create(create::Args),
}

impl Command {
    /// Runs one user operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
        }
    }
}
