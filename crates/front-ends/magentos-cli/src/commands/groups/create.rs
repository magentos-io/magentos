//! `magentos groups create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{CreateGroupRequest, GroupId, OrganizationId};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a group.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable group name, unique among its siblings.
    #[arg(long)]
    name: String,
    /// UUID of the organization that owns the group.
    #[arg(long)]
    organization_id: Uuid,
    /// UUID of the parent group; omit for a top-level group.
    #[arg(long)]
    parent_group_id: Option<Uuid>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's group creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("groups")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "group-create"),
        )
        .json(&CreateGroupRequest {
            organization_id: OrganizationId(args.organization_id),
            parent_group_id: args.parent_group_id.map(GroupId),
            name: args.name,
        })
        .send()
        .await?;
    client.print_response(response).await
}
