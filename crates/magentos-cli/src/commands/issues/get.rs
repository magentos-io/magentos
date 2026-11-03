//! `magentos issues get` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for reading one tracker issue.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Connection used to reach the tracker.
    #[arg(long)]
    connection_id: Uuid,
    /// Canonical issue identifier, such as `owner/repo#42`.
    #[arg(long)]
    external_id: String,
}

/// Calls the selected API version's issue endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let mut url =
        client.versioned_endpoint(&format!("connections/{}/issue", args.connection_id))?;
    url.query_pairs_mut()
        .append_pair("external_id", &args.external_id);
    let response = client.http().get(url).send().await?;
    client.print_response(response).await
}
