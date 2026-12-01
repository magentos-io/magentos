//! `magentos service-keys`: credentials of background services, such as the
//! worker's placement planner, issued by the identity service.

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{IssueServiceKeyRequest, ServiceScope, validate_issue_service_key};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Service key operations.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Issue a key; its secret is printed once.
    Issue(IssueArgs),
    /// List every service key, without secrets.
    List,
    /// Revoke a key; tokens already exchanged from it last until they expire.
    Revoke(RevokeArgs),
}

/// A scope, as the command line names it.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Scope {
    /// Read analytics' metrics and estimates (`io.magentos.analytics.read`).
    AnalyticsRead,
}

/// Arguments for issuing a key.
#[derive(ClapArgs)]
pub(crate) struct IssueArgs {
    /// What the key is for, such as `placement-planner`.
    #[arg(long)]
    name: String,
    /// What its tokens may do; repeat for more.
    #[arg(long = "scope", value_enum, required = true)]
    scopes: Vec<Scope>,
    /// Seconds until the key expires; never when absent.
    #[arg(long)]
    expires_in_seconds: Option<u32>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for revoking a key.
#[derive(ClapArgs)]
pub(crate) struct RevokeArgs {
    /// Key to revoke.
    #[arg(long)]
    key_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one service key operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let request = match self {
            Self::Issue(args) => {
                let request = IssueServiceKeyRequest {
                    name: args.name,
                    scopes: args
                        .scopes
                        .into_iter()
                        .map(|scope| match scope {
                            Scope::AnalyticsRead => ServiceScope::AnalyticsRead,
                        })
                        .collect(),
                    expires_in_seconds: args.expires_in_seconds,
                };
                validate_issue_service_key(&request)?;
                client
                    .http()
                    .post(client.identity_endpoint("service-keys")?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "service-key-issue"),
                    )
                    .json(&request)
            }
            Self::List => client.http().get(client.identity_endpoint("service-keys")?),
            Self::Revoke(args) => client
                .http()
                .delete(client.identity_endpoint(&format!("service-keys/{}", args.key_id))?)
                .header(
                    "Idempotency-Key",
                    idempotency_key(args.idempotency_key, "service-key-revoke"),
                ),
        };
        let response = request.send().await?;
        client.print_response(response).await
    }
}
