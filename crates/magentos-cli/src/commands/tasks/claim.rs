//! `magentos tasks claim` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{AgentId, ClaimTaskRequest};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for claiming a task.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task to claim.
    #[arg(long)]
    task_id: Uuid,
    /// Agent requesting exclusive work authority.
    #[arg(long)]
    agent_id: Uuid,
    /// Requested lease duration, subject to server policy.
    #[arg(long, default_value_t = 120)]
    lease_seconds: u32,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's task-claim endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let idempotency_key = args
        .idempotency_key
        .unwrap_or_else(|| format!("claim-{}", Uuid::new_v4()));
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("tasks/{}/claim", args.task_id))?)
        .header("Idempotency-Key", idempotency_key)
        .json(&ClaimTaskRequest {
            agent_id: AgentId(args.agent_id),
            requested_lease_seconds: args.lease_seconds,
        })
        .send()
        .await?;
    client.print_response(response).await
}
