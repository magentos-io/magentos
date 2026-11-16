//! Connection commands.

pub(crate) mod create;
pub(crate) mod discover;
pub(crate) mod oauth;

pub(crate) use oauth::open_browser;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Connection operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a provider or generic Git connection.
    Create(create::Args),
    /// List the repositories or projects a connection can reach.
    Discover(discover::Args),
    /// Authorize a connection through a local OAuth callback.
    #[command(name = "oauth")]
    OAuth(oauth::Args),
}

impl Command {
    /// Runs one connection operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::Discover(args) => discover::run(client, args).await,
            Self::OAuth(args) => oauth::run(client, args).await,
        }
    }
}
