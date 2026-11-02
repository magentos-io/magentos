//! Task commands.

pub(crate) mod claim;
pub(crate) mod create;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Task operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a task.
    Create(create::Args),
    /// Acquire a task lease.
    Claim(claim::Args),
}

impl Command {
    /// Runs one task operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Claim(args) => claim::run(client, args).await,
        }
    }
}
