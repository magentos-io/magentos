//! `magentos tasks create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{ConnectionId, CreateTaskRequest, RepositoryId, TaskExternalLinkRequest};
use url::Url;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a task.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Repository containing the task baseline.
    #[arg(long)]
    repository_id: Uuid,
    /// Concise work description.
    #[arg(long)]
    title: String,
    /// Immutable Git SHA-1 or SHA-256 baseline.
    #[arg(long)]
    base_sha: String,
    /// Connection used to reach the external tracker; requires `--external-id`.
    #[arg(long, requires = "external_id")]
    external_connection_id: Option<Uuid>,
    /// Ticket identifier in the external tracker; requires a connection.
    #[arg(long, requires = "external_connection_id")]
    external_id: Option<String>,
    /// Human-facing ticket URL; requires `--external-id`.
    #[arg(long, requires = "external_id")]
    external_url: Option<Url>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's task creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("tasks")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "task-create"),
        )
        .json(&CreateTaskRequest {
            repository_id: RepositoryId(args.repository_id),
            title: args.title,
            base_sha: args.base_sha,
            external_link: args.external_connection_id.zip(args.external_id).map(
                |(connection_id, external_id)| TaskExternalLinkRequest {
                    connection_id: ConnectionId(connection_id),
                    external_id,
                    url: args.external_url,
                },
            ),
        })
        .send()
        .await?;
    client.print_response(response).await
}
