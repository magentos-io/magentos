//! `magentos tasks control`: pause, resume, approve a gate of, or edit the
//! loop of an attempt in flight.

use std::path::PathBuf;

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{AttemptOutputQuery, ControlCommand, ControlRequest, TaskId};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// What to do, and to which attempt.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// The task.
    #[arg(long)]
    task_id: Uuid,
    /// The attempt's lease epoch; the latest that reported when absent.
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..))]
    epoch: Option<i64>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Stop between modules until resumed.
    Pause,
    /// Go on after a pause.
    Resume,
    /// Let the attempt pass the gate before a module.
    Approve {
        /// The module.
        module: String,
    },
    /// Refuse the gate before a module: the attempt releases the task.
    Reject {
        /// The module.
        module: String,
    },
    /// Replace the loop the attempt runs from its next module on.
    Loop {
        /// A JSON file holding the loop document.
        file: PathBuf,
    },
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
    let command = match args.action {
        Action::Pause => ControlCommand::Pause,
        Action::Resume => ControlCommand::Resume,
        Action::Approve { module } => ControlCommand::Approve { module },
        Action::Reject { module } => ControlCommand::Reject { module },
        Action::Loop { file } => {
            let text = std::fs::read_to_string(&file)
                .map_err(|error| CliError::Context(format!("cannot read the file: {error}")))?;
            let document = serde_json::from_str(&text)
                .map_err(|error| CliError::Context(format!("the file is not JSON: {error}")))?;
            ControlCommand::EditLoop { document }
        }
    };
    let operation = Operation::ControlAttempt {
        task_id,
        request: ControlRequest {
            lease_epoch,
            command,
        },
    };
    client.run_operation(operation, args.idempotency_key).await
}
