//! Kubectl-style `magentos inspect` command.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{
    client::ApiClient,
    commands::get::{self, Resource},
    error::CliError,
};

/// Arguments for reading one resource in detail.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Resource type to inspect.
    resource: Resource,
    /// Stable resource ID.
    id: Uuid,
}

/// Calls the selected API version's single-resource endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    get::run(
        client,
        get::Args {
            resource: args.resource,
            id: Some(args.id),
            organization_id: None,
            user_id: None,
            mine: false,
            parent_group_id: None,
            project_id: None,
            repository_id: None,
            status: None,
            tag: None,
            provider: None,
            limit: None,
        },
    )
    .await
}
