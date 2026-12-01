//! `magentos groups` membership implementations.

use clap::Args as ClapArgs;
use magentos_contracts::{GroupId, UserId};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for adding or removing one member.
#[derive(ClapArgs)]
pub(crate) struct ChangeArgs {
    /// UUID of the group.
    #[arg(long)]
    group_id: Uuid,
    /// UUID of the user.
    #[arg(long)]
    user_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for listing members.
#[derive(ClapArgs)]
pub(crate) struct ListArgs {
    /// UUID of the group.
    #[arg(long)]
    group_id: Uuid,
    /// Also include the members of every nested group.
    #[arg(long)]
    include_descendants: bool,
    /// Maximum number of members to return.
    #[arg(long)]
    limit: Option<u32>,
}

/// Makes the user a direct member of the group.
pub(crate) async fn add(client: &ApiClient, args: ChangeArgs) -> Result<(), CliError> {
    let operation = Operation::AddGroupMember {
        group_id: GroupId(args.group_id),
        user_id: UserId(args.user_id),
    };
    client.run_operation(operation, args.idempotency_key).await
}

/// Ends the user's direct membership of the group.
pub(crate) async fn remove(client: &ApiClient, args: ChangeArgs) -> Result<(), CliError> {
    let operation = Operation::RemoveGroupMember {
        group_id: GroupId(args.group_id),
        user_id: UserId(args.user_id),
    };
    client.run_operation(operation, args.idempotency_key).await
}

/// Calls the selected API version's member list endpoint.
pub(crate) async fn list(client: &ApiClient, args: ListArgs) -> Result<(), CliError> {
    let mut url = client.versioned_endpoint(&format!("groups/{}/members", args.group_id))?;
    if args.include_descendants {
        url.query_pairs_mut()
            .append_pair("include_descendants", "true");
    }
    if let Some(limit) = args.limit {
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string());
    }
    let response = client.http().get(url).send().await?;
    client.print_response(response).await
}
