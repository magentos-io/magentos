//! `magentos projects update` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{UpdateProjectRequest, validate_max_lease_seconds};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for changing a project's settings.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Project to change.
    #[arg(long)]
    project_id: Uuid,
    /// Longest lease an agent may hold, in seconds, from 60 to 1800. It applies
    /// to the next claim or renewal.
    #[arg(long)]
    max_lease_seconds: u32,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's project update endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    validate_max_lease_seconds(args.max_lease_seconds)?;
    let response = client
        .http()
        .patch(client.versioned_endpoint(&format!("projects/{}", args.project_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "project-update"),
        )
        .json(&UpdateProjectRequest {
            max_lease_seconds: args.max_lease_seconds,
        })
        .send()
        .await?;
    client.print_response(response).await
}
