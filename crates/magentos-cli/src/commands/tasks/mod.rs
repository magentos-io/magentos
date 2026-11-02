//! Task commands.

pub(crate) mod claim;
pub(crate) mod create;
pub(crate) mod get;
pub(crate) mod list;
pub(crate) mod release;
pub(crate) mod renew;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Task operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a task.
    Create(create::Args),
    /// Read a task with its repository, owner, Git connection, and lease.
    Get(get::Args),
    /// List tasks.
    List(list::Args),
    /// Acquire a task lease.
    Claim(claim::Args),
    /// Extend a task lease.
    Renew(renew::Args),
    /// Give a claimed task back.
    Release(release::Args),
}

impl Command {
    /// Runs one task operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Get(args) => get::run(client, args).await,
            Self::List(args) => list::run(client, args).await,
            Self::Claim(args) => claim::run(client, args).await,
            Self::Renew(args) => renew::run(client, args).await,
            Self::Release(args) => release::run(client, args).await,
        }
    }
}
