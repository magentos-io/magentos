//! User commands.

pub(crate) mod create;
pub(crate) mod selection;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// User operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a user.
    Create(create::Args),
    /// Select the user for later commands; MAGENTOS_USER_ID overrides it.
    Use(selection::UseArgs),
    /// Show the selected user.
    Current,
    /// Forget the stored selection.
    Clear,
}

impl Command {
    /// Runs one user operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Use(args) => selection::select(client, args).await,
            Self::Current => selection::current(client).await,
            Self::Clear => selection::clear(),
        }
    }
}
