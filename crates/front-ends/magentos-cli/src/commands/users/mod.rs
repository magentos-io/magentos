//! User commands. Users are accounts of the identity service, which the API
//! forwards `/identity` to; the control plane's copy follows from events.

pub(crate) mod create;

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::UserId;
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// User operations.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Invite a person by email; their first sign-in activates the account.
    Create(create::Args),
    /// Disable an account: it can no longer sign in.
    Disable(DisableArgs),
}

/// Arguments for disabling an account.
#[derive(ClapArgs)]
pub(crate) struct DisableArgs {
    /// The user to disable.
    #[arg(long)]
    user_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one user operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Disable(args) => {
                let operation = Operation::DisableAccount {
                    user_id: UserId(args.user_id),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}
