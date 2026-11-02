//! CLI command registration.

pub(crate) mod health;
pub(crate) mod projects;
pub(crate) mod repositories;
pub(crate) mod tasks;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Top-level resource commands.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Check API process liveness.
    Health,
    /// Manage projects.
    #[command(subcommand)]
    Projects(projects::Command),
    /// Manage repositories.
    #[command(subcommand)]
    Repositories(repositories::Command),
    /// Manage tasks.
    #[command(subcommand)]
    Tasks(tasks::Command),
}

impl Command {
    /// Runs one top-level command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Health => health::run(client).await,
            Self::Projects(command) => command.run(client).await,
            Self::Repositories(command) => command.run(client).await,
            Self::Tasks(command) => command.run(client).await,
        }
    }
}
