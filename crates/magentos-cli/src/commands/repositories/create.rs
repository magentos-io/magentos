//! `magentos repositories create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{ConnectionId, CreateRepositoryRequest, ProjectId};
use url::Url;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for registering a repository.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Owning project ID.
    #[arg(long)]
    project_id: Uuid,
    /// Repository display name.
    #[arg(long)]
    name: String,
    /// Git remote URL.
    #[arg(long)]
    git_remote_url: Url,
    /// Default integration target.
    #[arg(long, default_value = "refs/heads/main")]
    default_ref: String,
    /// Optional connection UUID for authenticated Git access.
    #[arg(long)]
    connection_id: Option<Uuid>,
}

/// Calls the selected API version's repository creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("repositories")?)
        .json(&CreateRepositoryRequest {
            project_id: ProjectId(args.project_id),
            name: args.name,
            git_remote_url: args.git_remote_url,
            default_ref: Some(args.default_ref),
            connection_id: args.connection_id.map(ConnectionId),
        })
        .send()
        .await?;
    client.print_response(response).await
}
