//! `magentos tasks release` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{AgentId, ReleaseTaskRequest};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for releasing a task.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task to give back.
    #[arg(long)]
    task_id: Uuid,
    /// Agent that holds the lease.
    #[arg(long)]
    agent_id: Uuid,
    /// Fencing epoch returned by the claim.
    #[arg(long)]
    lease_epoch: i64,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's task-release endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("tasks/{}/release", args.task_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "release"),
        )
        .json(&ReleaseTaskRequest {
            agent_id: AgentId(args.agent_id),
            lease_epoch: args.lease_epoch,
        })
        .send()
        .await?;
    client.print_response(response).await
}
