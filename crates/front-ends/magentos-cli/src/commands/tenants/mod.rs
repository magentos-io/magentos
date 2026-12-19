//! Tenant commands.

pub(crate) mod create;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Tenant operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a tenant.
    Create(create::Args),
    /// List tenants.
    List,
}

impl Command {
    /// Runs one tenant operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, args).await,
            Self::List => {
                let response = client
                    .http()
                    .get(client.versioned_endpoint("tenants")?)
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}
