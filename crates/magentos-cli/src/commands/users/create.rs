//! `magentos users create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::CreateUserRequest;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a user.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable user name.
    #[arg(long)]
    name: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's user creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("users")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "user-create"),
        )
        .json(&CreateUserRequest { name: args.name })
        .send()
        .await?;
    client.print_response(response).await
}
