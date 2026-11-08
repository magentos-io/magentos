//! Change commands.

pub(crate) mod get;
pub(crate) mod list;
pub(crate) mod propose;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Proposed-change operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Publish the result of a leased task as a change.
    Propose(propose::Args),
    /// Read a proposed change.
    Get(get::Args),
    /// List every change proposed for a task, oldest first.
    List(list::Args),
}

impl Command {
    /// Runs one change operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Propose(args) => propose::run(client, args).await,
            Self::Get(args) => get::run(client, args).await,
            Self::List(args) => list::run(client, args).await,
        }
    }
}
