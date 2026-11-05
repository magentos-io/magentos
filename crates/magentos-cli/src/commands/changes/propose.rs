//! `magentos changes propose` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{AgentId, ProposeChangeRequest};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for proposing the result of a leased task.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task the result belongs to.
    #[arg(long)]
    task_id: Uuid,
    /// Agent that holds the lease.
    #[arg(long)]
    agent_id: Uuid,
    /// Fencing epoch returned by the claim.
    #[arg(long)]
    lease_epoch: i64,
    /// Commit the agent produced, as a full SHA-1 or SHA-256 object ID.
    #[arg(long)]
    result_sha: String,
    /// Short name of the pushed branch that carries the result, without refs/heads/.
    #[arg(long)]
    branch: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's change proposal endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("tasks/{}/changes", args.task_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "change-propose"),
        )
        .json(&ProposeChangeRequest {
            agent_id: AgentId(args.agent_id),
            lease_epoch: args.lease_epoch,
            result_sha: args.result_sha,
            branch: args.branch,
        })
        .send()
        .await?;
    client.print_response(response).await
}
