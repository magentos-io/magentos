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
    /// Follow what every running attempt is doing, one JSON line per change.
    Watch,
    /// Show one host.
    Get(GetArgs),
    /// Trust a host, after checking its key's fingerprint against the one the
    /// runner prints: only a trusted host's runners receive secrets of an
    /// environment that asks for one.
    Trust(TrustArgs),
}

/// Arguments of `runner-hosts trust`.
#[derive(ClapArgs)]
pub(crate) struct TrustArgs {
    /// Host to trust.
    #[arg(long)]
    host_id: Uuid,
    /// Stop trusting it instead.
    #[arg(long)]
    revoke: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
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
            Self::Trust(args) => {
                let operation = magentos_ops::Operation::TrustRunnerHost {
                    host_id: magentos_contracts::RunnerHostId(args.host_id),
                    trusted: !args.revoke,
                };
                return client.run_operation(operation, args.idempotency_key).await;
            }
            Self::Watch => {
                let stream = client.api().attempt_activity_stream();
                return crate::commands::tasks::tail::follow(stream, |data| {
                    Ok(format!("{data}\n"))
                })
                .await;
            }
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
