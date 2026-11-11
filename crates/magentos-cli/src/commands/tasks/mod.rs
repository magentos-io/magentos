//! Task commands.

pub(crate) mod claim;
pub(crate) mod create;
pub(crate) mod depend;
pub(crate) mod get;
pub(crate) mod list;
pub(crate) mod release;
pub(crate) mod renew;
pub(crate) mod requeue;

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
    /// Send a failed or blocked task back to the queue with more attempts
    /// (operator token required).
    Requeue(requeue::Args),
    /// Make a task wait until another of its project completes; agents
    /// cannot claim it before (operator token required).
    Depend(depend::Args),
    /// Stop a task waiting on another (operator token required).
    Undepend(depend::Args),
    /// List which tasks wait on which (operator token required).
    Dependencies(depend::ListArgs),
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
            Self::Requeue(args) => requeue::run(client, args).await,
            Self::Depend(args) => depend::run(client, args, false).await,
            Self::Undepend(args) => depend::run(client, args, true).await,
            Self::Dependencies(args) => depend::list(client, args).await,
        }
    }
}
