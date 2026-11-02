//! `magentos tasks create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{CreateTaskRequest, RepositoryId};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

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
}

/// Calls the selected API version's task creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("tasks")?)
        .json(&CreateTaskRequest {
            repository_id: RepositoryId(args.repository_id),
            title: args.title,
            base_sha: args.base_sha,
        })
        .send()
        .await?;
    client.print_response(response).await
}
