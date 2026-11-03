//! Context-oriented `magentos tree` command.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{client::ApiClient, commands::get::Resource, error::CliError};

/// Displays the ownership context below one public resource.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Resource type at the root of the context.
    resource: Resource,
    /// Stable resource ID.
    id: Uuid,
}

/// Calls the API tree endpoint and prints its typed JSON response.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let singular = match args.resource {
        Resource::Organizations => "organization",
        Resource::Users => "user",
        Resource::Projects => "project",
        Resource::Repositories => "repository",
        Resource::Connections => "connection",
        Resource::Tasks => "task",
        Resource::Groups => "group",
    };
    let response = client
        .http()
        .get(client.versioned_endpoint(&format!("tree/{singular}/{}", args.id))?)
        .send()
        .await?;
    client.print_response(response).await
}
