//! `magentos changes approve` and `magentos changes reject` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::ChangeId;
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for an operator's verdict on a change.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Change to approve or reject.
    #[arg(long)]
    change_id: Uuid,
    /// Why, for the record: what you checked, or what is wrong.
    #[arg(long)]
    note: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Approves the change and prints its integration.
pub(crate) async fn approve(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let operation = Operation::ApproveChange {
        change_id: ChangeId(args.change_id),
        note: args.note,
    };
    client.run_operation(operation, args.idempotency_key).await
}

/// Rejects the change and prints its integration.
pub(crate) async fn reject(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let operation = Operation::RejectChange {
        change_id: ChangeId(args.change_id),
        note: args.note,
    };
    client.run_operation(operation, args.idempotency_key).await
}
