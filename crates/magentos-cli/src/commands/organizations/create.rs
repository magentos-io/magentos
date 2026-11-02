//! `magentos organizations create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::CreateOrganizationRequest;

use crate::{client::ApiClient, error::CliError};

/// Arguments for creating an organization.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable organization name.
    #[arg(long)]
    name: String,
}

/// Calls the selected API version's organization creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("organizations")?)
        .json(&CreateOrganizationRequest { name: args.name })
        .send()
        .await?;
    client.print_response(response).await
}
