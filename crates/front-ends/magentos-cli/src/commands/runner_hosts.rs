//! `magentos runner-hosts`: the machines `magentos run` works on, with what
//! they report and accept (administrators).

use clap::{Args as ClapArgs, Subcommand};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Runner host reads.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List every host, most recently reported first, with its availability
    /// while fresh.
    List,
    /// Show one host.
    Get(GetArgs),
}

/// Arguments naming a host.
#[derive(ClapArgs)]
pub(crate) struct GetArgs {
    /// Host to show.
    #[arg(long)]
    host_id: Uuid,
}

impl Command {
    /// Runs one runner host read.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let path = match self {
            Self::List => "runner-hosts".to_owned(),
            Self::Get(args) => format!("runner-hosts/{}", args.host_id),
        };
        let response = client
            .http()
            .get(client.versioned_endpoint(&path)?)
            .send()
            .await?;
        client.print_response(response).await
    }
}
