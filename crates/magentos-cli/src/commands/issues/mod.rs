//! Tracker issue commands.

pub(crate) mod get;
pub(crate) mod list;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Read issues from the external tracker behind a connection.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List issues in a repository or project.
    List(list::Args),
    /// Read one issue.
    Get(get::Args),
}

impl Command {
    /// Runs one issue operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List(args) => list::run(client, args).await,
            Self::Get(args) => get::run(client, args).await,
        }
    }
}
