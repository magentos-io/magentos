//! `magentos tasks renew` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{AgentId, RenewTaskRequest};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for extending a task lease.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task whose lease to extend.
    #[arg(long)]
    task_id: Uuid,
    /// Agent that holds the lease.
    #[arg(long)]
    agent_id: Uuid,
    /// Fencing epoch returned by the claim.
    #[arg(long)]
    lease_epoch: i64,
    /// Requested lease duration from now, subject to server policy.
    #[arg(long, default_value_t = 120)]
    lease_seconds: u32,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's lease-renewal endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("tasks/{}/renew", args.task_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "renew"),
        )
        .json(&RenewTaskRequest {
            agent_id: AgentId(args.agent_id),
            lease_epoch: args.lease_epoch,
            requested_lease_seconds: args.lease_seconds,
        })
        .send()
        .await?;
    client.print_response(response).await
}
