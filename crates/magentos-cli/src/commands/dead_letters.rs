//! `magentos dead-letters` implementation.

use clap::{Args as ClapArgs, Subcommand};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Deliveries the worker gave up on (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List them, newest first.
    List,
    /// Send one back to the worker with a fresh set of attempts.
    Retry(RetryArgs),
}

/// Arguments for sending a dead letter back.
#[derive(ClapArgs)]
pub(crate) struct RetryArgs {
    /// Dead letter to send back.
    #[arg(long)]
    delivery_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one dead-letter operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List => {
                let listed = client.api().list_dead_letters().await?;
                println!("{}", serde_json::to_string(&listed)?);
                Ok(())
            }
            Self::Retry(args) => {
                let operation = Operation::RetryDeadLetter {
                    delivery_id: args.delivery_id,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}
