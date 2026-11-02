//! `magentos projects create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::CreateProjectRequest;

use crate::{client::ApiClient, error::CliError};

/// Arguments for creating a project.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable project name.
    #[arg(long)]
    name: String,
}

/// Calls the selected API version's project creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("projects")?)
        .json(&CreateProjectRequest { name: args.name })
        .send()
        .await?;
    client.print_response(response).await
}
