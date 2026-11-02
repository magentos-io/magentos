//! CLI command registration.

pub(crate) mod connections;
pub(crate) mod health;
pub(crate) mod organizations;
pub(crate) mod projects;
pub(crate) mod repositories;
pub(crate) mod tasks;
pub(crate) mod users;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Top-level resource commands.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Check API process liveness.
    Health,
    /// Manage provider and Git connections.
    #[command(subcommand)]
    Connections(connections::Command),
    /// Manage organizations.
    #[command(subcommand)]
    Organizations(organizations::Command),
    /// Manage users.
    #[command(subcommand)]
    Users(users::Command),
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
            Self::Connections(command) => command.run(client).await,
            Self::Organizations(command) => command.run(client).await,
            Self::Users(command) => command.run(client).await,
            Self::Projects(command) => command.run(client).await,
            Self::Repositories(command) => command.run(client).await,
            Self::Tasks(command) => command.run(client).await,
        }
    }
}
