//! `magentos users create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::CreateUserRequest;

use crate::{client::ApiClient, error::CliError};

/// Arguments for creating a user.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable user name.
    #[arg(long)]
    name: String,
}

/// Calls the selected API version's user creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint("users")?)
        .json(&CreateUserRequest { name: args.name })
        .send()
        .await?;
    client.print_response(response).await
}
