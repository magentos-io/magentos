//! `magentos users create`: invites a person at the identity service.

use clap::Args as ClapArgs;
use magentos_contracts::CreateAccountRequest;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for inviting a person.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Their email address.
    #[arg(long)]
    email: String,
    /// The name shown for them.
    #[arg(long)]
    name: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Creates the account; the control plane's user follows within seconds.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let account = client
        .api()
        .create_account(
            &CreateAccountRequest {
                email: args.email,
                display_name: args.name,
            },
            &idempotency_key(args.idempotency_key, "user-create"),
        )
        .await?;
    println!("{}", serde_json::to_string_pretty(&account)?);
    Ok(())
}
