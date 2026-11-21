//! `magentos tasks get` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for reading a task.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task to read.
    #[arg(long)]
    task_id: Uuid,
}

/// Calls the selected API version's task read endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint(&format!("tasks/{}", args.task_id))?)
        .send()
        .await?;
    client.print_response(response).await
}
