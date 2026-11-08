//! `magentos changes list` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for listing a task's changes.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task whose changes to list.
    #[arg(long)]
    task_id: Uuid,
}

/// Calls the selected API version's change list endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint("changes")?)
        .query(&[("task_id", args.task_id)])
        .send()
        .await?;
    client.print_response(response).await
}
