//! `magentos tasks list` implementation.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for listing tasks.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Only tasks in this repository.
    #[arg(long)]
    repository_id: Option<Uuid>,
    /// Only tasks in this lifecycle state, such as `ready`.
    #[arg(long)]
    status: Option<String>,
    /// Maximum number of tasks to return.
    #[arg(long)]
    limit: Option<u32>,
}

/// Calls the selected API version's task listing endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let mut url = client.versioned_endpoint("tasks")?;
    {
        let mut query = url.query_pairs_mut();
        if let Some(repository_id) = args.repository_id {
            query.append_pair("repository_id", &repository_id.to_string());
        }
        if let Some(status) = args.status {
            query.append_pair("status", &status);
        }
        if let Some(limit) = args.limit {
            query.append_pair("limit", &limit.to_string());
        }
    }
    let response = client.http().get(url).send().await?;
    client.print_response(response).await
}
