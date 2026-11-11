//! `magentos tasks requeue` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::TaskId;
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for sending a failed or blocked task back to the queue
/// (operator token required).
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task to requeue.
    #[arg(long)]
    task_id: Uuid,
    /// Claims the task gets from now on, 1 to 10.
    #[arg(long, default_value_t = 1)]
    extra_attempts: u32,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Requeues the task and prints it.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let operation = Operation::RequeueTask {
        task_id: TaskId(args.task_id),
        extra_attempts: args.extra_attempts,
    };
    client.run_operation(operation, args.idempotency_key).await
}
