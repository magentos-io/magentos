//! `magentos tui`: the interactive operator console.

use crate::{client::ApiClient, error::CliError};

/// Hands the terminal to the console until the operator quits.
pub(crate) async fn run(client: &ApiClient) -> Result<(), CliError> {
    Ok(magentos_tui::run(client.api().clone()).await?)
}
