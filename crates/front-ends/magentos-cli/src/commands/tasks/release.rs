//! `magentos tasks release` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::TaskId;
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for releasing a task: an agent's own lease, or with the
/// operator token any holder's.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task to give back.
    #[arg(long)]
    task_id: Uuid,
    /// Fencing epoch returned by the claim.
    #[arg(long)]
    lease_epoch: i64,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Releases the task's current lease and prints the task.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let operation = Operation::ReleaseTask {
        task_id: TaskId(args.task_id),
        lease_epoch: args.lease_epoch,
    };
    client.run_operation(operation, args.idempotency_key).await
}
