//! User commands. Users are accounts of the identity service, which the API
//! forwards `/identity` to; the control plane's copy follows from events.

pub(crate) mod create;

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::UserId;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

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
                let account = client
                    .api()
                    .disable_account(
                        UserId(args.user_id),
                        &idempotency_key(args.idempotency_key, "user-disable"),
                    )
                    .await?;
                println!("{}", serde_json::to_string_pretty(&account)?);
                Ok(())
            }
        }
    }
}
