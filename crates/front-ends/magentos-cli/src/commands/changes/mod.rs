//! Change commands.

pub(crate) mod get;
pub(crate) mod list;
pub(crate) mod propose;
pub(crate) mod review;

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
    /// Approve a change (operator token required). The worker merges it once
    /// its checks pass and it has the approvals its repository requires.
    Approve(review::Args),
    /// Reject a change (operator token required): it ends, and its task goes
    /// back to the queue while it has attempts left.
    Reject(review::Args),
}

impl Command {
    /// Runs one change operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Propose(args) => propose::run(client, args).await,
            Self::Get(args) => get::run(client, args).await,
            Self::List(args) => list::run(client, args).await,
            Self::Approve(args) => review::approve(client, args).await,
            Self::Reject(args) => review::reject(client, args).await,
        }
    }
}
