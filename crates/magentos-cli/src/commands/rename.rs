//! `magentos rename` implementation.

use clap::{Args as ClapArgs, ValueEnum};
use magentos_contracts::{ResourceKind, validate_name};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// A resource that has a name to change.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Renamable {
    #[value(alias = "organizations")]
    Organization,
    #[value(alias = "users")]
    User,
    #[value(alias = "groups")]
    Group,
    #[value(alias = "connections")]
    Connection,
    #[value(alias = "projects")]
    Project,
    #[value(alias = "repositories", alias = "repo")]
    Repository,
}

impl From<Renamable> for ResourceKind {
    fn from(resource: Renamable) -> Self {
        match resource {
            Renamable::Organization => Self::Organization,
            Renamable::User => Self::User,
            Renamable::Group => Self::Group,
            Renamable::Connection => Self::Connection,
            Renamable::Project => Self::Project,
            Renamable::Repository => Self::Repository,
        }
    }
}

/// Arguments for renaming a resource (operator token required).
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Kind of resource to rename.
    resource: Renamable,
    /// Stable resource ID.
    id: Uuid,
    /// New name, unique where the resource's kind requires it.
    name: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Renames the resource and prints it.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    validate_name(&args.name)?;
    let operation = Operation::Rename {
        resource: args.resource.into(),
        id: args.id,
        name: args.name,
    };
    client.run_operation(operation, args.idempotency_key).await
}
