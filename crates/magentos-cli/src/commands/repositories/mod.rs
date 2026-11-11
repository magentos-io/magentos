//! Repository commands.

pub(crate) mod create;
pub(crate) mod set_connection;
pub(crate) mod update;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Repository operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Register a repository.
    Create(create::Args),
    /// Point a repository at another connection, or detach it.
    SetConnection(set_connection::Args),
    /// Rename a repository, or change its remote, default ref, or
    /// integration policy (operator token required).
    Update(update::Args),
}

impl Command {
    /// Runs one repository operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::SetConnection(args) => set_connection::run(client, args).await,
            Self::Update(args) => update::run(client, args).await,
        }
    }
}
