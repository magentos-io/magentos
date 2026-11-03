//! `magentos connections discover` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for discovering the repositories or projects behind a connection.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Connection used to reach the provider.
    #[arg(long)]
    connection_id: Uuid,
    /// Maximum number of results to return.
    #[arg(long)]
    limit: Option<u32>,
    /// Cursor from a previous page's `next_cursor`.
    #[arg(long)]
    cursor: Option<String>,
}

/// Calls the selected API version's discovery endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let mut url =
        client.versioned_endpoint(&format!("connections/{}/discover", args.connection_id))?;
    {
        let mut query = url.query_pairs_mut();
        if let Some(limit) = args.limit {
            query.append_pair("limit", &limit.to_string());
        }
        if let Some(cursor) = args.cursor {
            query.append_pair("cursor", &cursor);
        }
    }
    let response = client.http().get(url).send().await?;
    client.print_response(response).await
}
