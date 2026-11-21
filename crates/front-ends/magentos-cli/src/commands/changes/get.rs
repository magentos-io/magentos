//! `magentos changes get` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for reading a proposed change.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Change to read.
    #[arg(long)]
    change_id: Uuid,
}

/// Calls the selected API version's change read endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint(&format!("changes/{}", args.change_id))?)
        .send()
        .await?;
    client.print_response(response).await
}
