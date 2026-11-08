//! `magentos repositories set-connection` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{ConnectionId, SetRepositoryConnectionRequest};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for changing a repository's connection.
#[derive(ClapArgs)]
#[command(group = clap::ArgGroup::new("target").required(true).args(["connection_id", "detach"]))]
pub(crate) struct Args {
    /// Repository to update.
    #[arg(long)]
    repository_id: Uuid,
    /// Connection the repository uses from now on.
    #[arg(long)]
    connection_id: Option<Uuid>,
    /// Detach the repository from any connection.
    #[arg(long)]
    detach: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's repository connection endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let path = format!("repositories/{}/connection", args.repository_id);
    let response = client
        .http()
        .put(client.versioned_endpoint(&path)?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "repository-set-connection"),
        )
        .json(&SetRepositoryConnectionRequest {
            connection_id: args.connection_id.map(ConnectionId),
        })
        .send()
        .await?;
    client.print_response(response).await
}
