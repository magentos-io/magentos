//! `magentos issues list` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for listing issues in a tracker repository or project.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Connection used to reach the tracker.
    #[arg(long)]
    connection_id: Uuid,
    /// Repository or project to read, such as `owner/repo`; see `connections discover`.
    #[arg(long)]
    target: String,
    /// Only issues in this normalized state.
    #[arg(long, value_parser = ["open", "in_progress", "done"])]
    state: Option<String>,
    /// Maximum number of issues to return.
    #[arg(long)]
    limit: Option<u32>,
    /// Cursor from a previous page's `next_cursor`.
    #[arg(long)]
    cursor: Option<String>,
}

/// Calls the selected API version's issue listing endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let mut url =
        client.versioned_endpoint(&format!("connections/{}/issues", args.connection_id))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("target", &args.target);
        if let Some(state) = args.state {
            query.append_pair("state", &state);
        }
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
