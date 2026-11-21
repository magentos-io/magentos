//! `magentos organizations create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::CreateOrganizationRequest;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating an organization.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable organization name.
    #[arg(long)]
    name: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's organization creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("organizations")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "organization-create"),
        )
        .json(&CreateOrganizationRequest { name: args.name })
        .send()
        .await?;
    client.print_response(response).await
}
