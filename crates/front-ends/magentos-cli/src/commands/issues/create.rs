//! `magentos issues create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{CreateTrackerIssueRequest, validate_create_tracker_issue};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for opening a tracker issue.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Connection used to reach the tracker.
    #[arg(long)]
    connection_id: Uuid,
    /// Where to open it, such as `owner/repo` on GitHub.
    #[arg(long)]
    target: String,
    /// Issue title.
    #[arg(long)]
    title: String,
    /// Issue body.
    #[arg(long, default_value = "")]
    description: String,
    /// Stable key used to safely retry this mutation: a retry with it never
    /// opens a second issue.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's issue creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let request = CreateTrackerIssueRequest {
        target: args.target,
        title: args.title,
        description: args.description,
    };
    validate_create_tracker_issue(&request)?;
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("connections/{}/issues", args.connection_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "issue-create"),
        )
        .json(&request)
        .send()
        .await?;
    client.print_response(response).await
}
