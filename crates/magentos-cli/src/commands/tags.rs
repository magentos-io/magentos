//! `magentos tags` implementations.

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{SetTagRequest, TagKey, TagSelector};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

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
    fn path(&self) -> String {
        let resource = match self.resource {
            TaggableResource::Project => "project",
            TaggableResource::Repository => "repository",
            TaggableResource::Task => "task",
        };
        format!("tags/{resource}/{}", self.id)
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
    let path = format!("{}/{}", args.target.path(), tag.key.as_str());
    let response = client
        .http()
        .put(client.versioned_endpoint(&path)?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "tag-set"),
        )
        .json(&SetTagRequest {
            value: tag.value.unwrap_or_default(),
        })
        .send()
        .await?;
    client.print_response(response).await
}

async fn remove(client: &ApiClient, args: RemoveArgs) -> Result<(), CliError> {
    let key = TagKey::new(args.key)?;
    let path = format!("{}/{}", args.target.path(), key.as_str());
    let response = client
        .http()
        .delete(client.versioned_endpoint(&path)?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "tag-remove"),
        )
        .send()
        .await?;
    client.print_response(response).await
}

async fn list(client: &ApiClient, target: Target) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint(&target.path())?)
        .send()
        .await?;
    client.print_response(response).await
}
