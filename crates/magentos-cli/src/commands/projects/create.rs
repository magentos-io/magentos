//! `magentos projects create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::CreateProjectRequest;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a project.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable project name.
    #[arg(long)]
    name: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's project creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("projects")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "project-create"),
        )
        .json(&CreateProjectRequest { name: args.name })
        .send()
        .await?;
    client.print_response(response).await
}
