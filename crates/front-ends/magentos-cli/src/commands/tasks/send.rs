//! `magentos tasks send`: a message for the agent working on a task.

use clap::Args as ClapArgs;
use magentos_contracts::{AttemptOutputQuery, TaskId};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// The message, and the attempt it is for.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// The task.
    #[arg(long)]
    task_id: Uuid,
    /// What to tell the agent.
    #[arg(long)]
    message: String,
    /// The attempt's lease epoch; the latest that reported when absent.
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..))]
    epoch: Option<i64>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let task_id = TaskId(args.task_id);
    let lease_epoch = match args.epoch {
        Some(epoch) => epoch,
        None => {
            client
                .api()
                .attempt_output(
                    task_id,
                    &AttemptOutputQuery {
                        limit: Some(1),
                        ..AttemptOutputQuery::default()
                    },
                )
                .await?
                .lease_epoch
        }
    };
    if lease_epoch == 0 {
        return Err(CliError::Context(
            "no attempt of this task has reported yet; pass --epoch".to_owned(),
        ));
    }
    let operation = Operation::SendMessage {
        task_id,
        lease_epoch,
        body: args.message,
    };
    client.run_operation(operation, args.idempotency_key).await
}
