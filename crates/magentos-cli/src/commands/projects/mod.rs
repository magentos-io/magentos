//! Project commands.

pub(crate) mod create;
pub(crate) mod update;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Project operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a project.
    Create(create::Args),
    /// Change a project's settings, such as its lease cap.
    Update(update::Args),
}

impl Command {
    /// Runs one project operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Update(args) => update::run(client, args).await,
        }
    }
}
