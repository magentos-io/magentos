//! Organization commands.

pub(crate) mod create;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Organization operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create an organization.
    Create(create::Args),
}

impl Command {
    /// Runs one organization operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
        }
    }
}
