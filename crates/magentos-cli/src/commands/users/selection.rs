//! `magentos users use`, `current`, and `clear` implementations.

use std::env;

use clap::Args as ClapArgs;
use uuid::Uuid;

use crate::{
    client::ApiClient,
    context::{self, USER_ENV},
    error::CliError,
};

/// Arguments for selecting the current user.
#[derive(ClapArgs)]
pub(crate) struct UseArgs {
    /// UUID of an existing user.
    user_id: Uuid,
}

/// Confirms the user exists, then stores the selection for later commands.
pub(crate) async fn select(client: &ApiClient, args: UseArgs) -> Result<(), CliError> {
    let response = fetch(client, args.user_id).await?;
    let response = crate::client::ensure_success(response).await?;
    context::select_user(args.user_id)?;
    if env::var(USER_ENV).is_ok_and(|value| !value.is_empty()) {
        eprintln!("warning: {USER_ENV} is set and overrides this selection");
    }
    println!("{}", response.text().await?);
    Ok(())
}

/// Prints the selected user.
pub(crate) async fn current(client: &ApiClient) -> Result<(), CliError> {
    let response = fetch(client, client.require_user(None)?).await?;
    client.print_response(response).await
}

/// Forgets the stored selection.
pub(crate) fn clear() -> Result<(), CliError> {
    context::clear_user()
}

async fn fetch(client: &ApiClient, user_id: Uuid) -> Result<reqwest::Response, CliError> {
    Ok(client
        .http()
        .get(client.versioned_endpoint(&format!("users/{user_id}"))?)
        .send()
        .await?)
}
