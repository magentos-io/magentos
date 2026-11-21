//! Force-gated `magentos delete` command.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    commands::get::Resource,
    error::CliError,
};

/// Deletes one public resource.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Resource type to delete.
    resource: Resource,
    /// Stable resource ID.
    id: Uuid,
    /// Remove or detach dependent records instead of rejecting the deletion.
    #[arg(long)]
    force: bool,
    /// Key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's force-gated delete endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let mut url = client.versioned_endpoint(&format!("{}/{}", args.resource.path(), args.id))?;
    if args.force {
        url.query_pairs_mut().append_pair("force", "true");
    }
    let response = client
        .http()
        .delete(url)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "delete"),
        )
        .send()
        .await?;
    client.print_response(response).await
}
