//! `magentos tags` implementations.

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{ResourceKind, TagKey, TagSelector};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Tag operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Set a `key` or `key=value` tag, replacing any existing value.
    Set(SetArgs),
    /// Remove a tag by key.
    Remove(RemoveArgs),
    /// List the tags on a resource.
    List(Target),
}

impl Command {
    /// Runs one tag operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Set(args) => set(client, args).await,
            Self::Remove(args) => remove(client, args).await,
            Self::List(target) => list(client, target).await,
        }
    }
}

/// A resource kind that can carry tags.
#[derive(Clone, Copy, ValueEnum)]
enum TaggableResource {
    /// A project.
    Project,
    /// A repository.
    #[value(alias = "repo")]
    Repository,
    /// A task.
    Task,
    /// An agent: its `io.magentos.agent.<kind>.<name>` tags say what it
    /// offers the tasks that require it.
    Agent,
}

/// The resource a tag command acts on.
#[derive(ClapArgs)]
pub(crate) struct Target {
    /// Resource type.
    resource: TaggableResource,
    /// Stable resource ID.
    id: Uuid,
}

impl Target {
    fn kind(&self) -> ResourceKind {
        match self.resource {
            TaggableResource::Project => ResourceKind::Project,
            TaggableResource::Repository => ResourceKind::Repository,
            TaggableResource::Task => ResourceKind::Task,
            TaggableResource::Agent => ResourceKind::Agent,
        }
    }

    fn path(&self) -> String {
        format!("tags/{}/{}", self.kind().aggregate_type(), self.id)
    }
}

/// Arguments for setting a tag.
#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    #[command(flatten)]
    target: Target,
    /// Tag as `key` or `key=value`.
    tag: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for removing a tag.
#[derive(ClapArgs)]
pub(crate) struct RemoveArgs {
    #[command(flatten)]
    target: Target,
    /// Tag key.
    key: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

async fn set(client: &ApiClient, args: SetArgs) -> Result<(), CliError> {
    let tag = TagSelector::parse(&args.tag)?;
    if let Some(name) = tag
        .key
        .as_str()
        .strip_prefix(magentos_contracts::LEGACY_REQUIREMENT_PREFIX)
    {
        let prefix = match args.target.resource {
            TaggableResource::Agent => magentos_contracts::AGENT_CAPABILITY_PREFIX,
            _ => magentos_contracts::TASK_REQUIREMENT_PREFIX,
        };
        eprintln!(
            "warning: requires.* tags are read as labels for one release only; use \
             {prefix}label.{name}"
        );
    }
    let operation = Operation::SetTag {
        resource: args.target.kind(),
        id: args.target.id,
        key: tag.key.as_str().to_owned(),
        value: tag.value.unwrap_or_default(),
    };
    client.run_operation(operation, args.idempotency_key).await
}

async fn remove(client: &ApiClient, args: RemoveArgs) -> Result<(), CliError> {
    let key = TagKey::new(args.key)?;
    let operation = Operation::RemoveTag {
        resource: args.target.kind(),
        id: args.target.id,
        key: key.as_str().to_owned(),
    };
    client.run_operation(operation, args.idempotency_key).await
}

async fn list(client: &ApiClient, target: Target) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint(&target.path())?)
        .send()
        .await?;
    client.print_response(response).await
}
