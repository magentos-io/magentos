//! Project commands.

pub(crate) mod create;
pub(crate) mod placement;
pub(crate) mod update;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Project operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a project.
    Create(create::Args),
    /// Rename a project or change its lease cap.
    Update(update::Args),
    /// Show how the project's ready tasks are matched to runner slots.
    PlacementPolicy(placement::GetArgs),
    /// Set the project's placement policy from a TOML file.
    SetPlacementPolicy(placement::SetArgs),
    /// Show what the planner would reserve now, under a policy to try.
    SimulatePlacement(placement::SimulateArgs),
}

impl Command {
    /// Runs one project operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Update(args) => update::run(client, args).await,
            Self::PlacementPolicy(args) => placement::get(client, args).await,
            Self::SetPlacementPolicy(args) => placement::set(client, args).await,
            Self::SimulatePlacement(args) => placement::simulate(client, args).await,
        }
    }
}
