//! `magentos sync` implementations: environments mirrored to or from an
//! external platform, with one source (ADR 0017).

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{
    ConnectionId, CreateSyncLinkRequest, EnvironmentName, SyncDirection, SyncLinkId,
    validate_create_sync_link,
};
use magentos_ops::Operation;
use uuid::Uuid;

use super::secrets::Scope;
use crate::{client::ApiClient, error::CliError};

/// Sync links (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List a scope's sync links.
    List(ScopeArgs),
    /// Link an environment to a repository of a connected platform.
    Create(CreateArgs),
    /// Show what a run would change, without changing anything.
    Plan(LinkArgs),
    /// Mirror the environment to or from the platform, as the link says.
    Run(RunArgs),
    /// Remove a link; the platform keeps what it holds.
    Delete(RunArgs),
}

#[derive(ClapArgs)]
pub(crate) struct ScopeArgs {
    #[command(flatten)]
    scope: Scope,
}

/// Which side is the source.
#[derive(Clone, Copy, ValueEnum)]
enum Direction {
    /// Magentos is the source; the platform is changed.
    Push,
    /// The platform is the source; Magentos is changed. Secrets cannot be
    /// read from a platform, so a pull brings variables and names secrets.
    Pull,
}

#[derive(ClapArgs)]
pub(crate) struct CreateArgs {
    #[command(flatten)]
    scope: Scope,
    /// The environment to mirror; the scope's base layer when absent.
    #[arg(long, value_name = "NAME")]
    environment: Option<String>,
    /// The connection that reaches the platform.
    #[arg(long)]
    connection_id: Uuid,
    /// The repository on the platform, `owner/name`.
    #[arg(long)]
    repository: String,
    /// The platform's environment of that repository; the repository's own
    /// variables and secrets when absent.
    #[arg(long, value_name = "NAME")]
    remote_environment: Option<String>,
    /// Which side is the source.
    #[arg(long, value_enum)]
    direction: Direction,
    /// Delete from the destination what the source lacks. Off by default.
    #[arg(long)]
    prune: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[derive(ClapArgs)]
pub(crate) struct LinkArgs {
    #[command(flatten)]
    scope: Scope,
    /// The link's identifier.
    #[arg(long)]
    link_id: Uuid,
}

#[derive(ClapArgs)]
pub(crate) struct RunArgs {
    #[command(flatten)]
    scope: Scope,
    /// The link's identifier.
    #[arg(long)]
    link_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one sync operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List(args) => {
                let links = client.api().list_sync_links(args.scope.scope()).await?;
                println!("{}", serde_json::to_string(&links)?);
                Ok(())
            }
            Self::Create(args) => {
                let request = CreateSyncLinkRequest {
                    environment: args.environment.map(EnvironmentName::new).transpose()?,
                    connection_id: ConnectionId(args.connection_id),
                    repository: args.repository,
                    remote_environment: args.remote_environment,
                    direction: match args.direction {
                        Direction::Push => SyncDirection::Push,
                        Direction::Pull => SyncDirection::Pull,
                    },
                    prune: args.prune,
                };
                validate_create_sync_link(&request)?;
                let operation = Operation::CreateSyncLink {
                    scope: args.scope.scope(),
                    request,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Plan(args) => {
                let plan = client
                    .api()
                    .plan_sync_link(args.scope.scope(), SyncLinkId(args.link_id))
                    .await?;
                println!("{}", serde_json::to_string(&plan)?);
                Ok(())
            }
            Self::Run(args) => {
                let operation = Operation::RunSyncLink {
                    scope: args.scope.scope(),
                    link_id: SyncLinkId(args.link_id),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Delete(args) => {
                let operation = Operation::DeleteSyncLink {
                    scope: args.scope.scope(),
                    link_id: SyncLinkId(args.link_id),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}
