//! `magentos groups` membership implementations.

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for adding or removing one member.
#[derive(ClapArgs)]
pub(crate) struct ChangeArgs {
    /// UUID of the group.
    #[arg(long)]
    group_id: Uuid,
    /// UUID of the user; defaults to the selected user.
    #[arg(long)]
    user_id: Option<Uuid>,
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

/// Calls the selected API version's add-member endpoint.
pub(crate) async fn add(client: &ApiClient, args: ChangeArgs) -> Result<(), CliError> {
    let url = member_url(client, &args)?;
    let response = client
        .http()
        .put(url)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "group-member-add"),
        )
        .send()
        .await?;
    client.print_response(response).await
}

/// Calls the selected API version's remove-member endpoint.
pub(crate) async fn remove(client: &ApiClient, args: ChangeArgs) -> Result<(), CliError> {
    let url = member_url(client, &args)?;
    let response = client
        .http()
        .delete(url)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "group-member-remove"),
        )
        .send()
        .await?;
    client.print_response(response).await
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

fn member_url(client: &ApiClient, args: &ChangeArgs) -> Result<url::Url, CliError> {
    let user_id = client.require_user(args.user_id)?;
    client.versioned_endpoint(&format!("groups/{}/members/{user_id}", args.group_id))
}
