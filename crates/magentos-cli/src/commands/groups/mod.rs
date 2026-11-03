//! Group commands.

pub(crate) mod create;
pub(crate) mod members;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Group operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a top-level or nested group.
    Create(create::Args),
    /// Add a user to a group; defaults to the selected user.
    AddMember(members::ChangeArgs),
    /// Remove a user from a group; defaults to the selected user.
    RemoveMember(members::ChangeArgs),
    /// List a group's members.
    Members(members::ListArgs),
}

impl Command {
    /// Runs one group operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::AddMember(args) => members::add(client, args).await,
            Self::RemoveMember(args) => members::remove(client, args).await,
            Self::Members(args) => members::list(client, args).await,
        }
    }
}
