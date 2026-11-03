//! Kubectl-style `magentos get` command.

use clap::{Args as ClapArgs, ValueEnum};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// A public Magentos resource that can be read through the API.
#[derive(Clone, Debug, ValueEnum)]
pub(crate) enum Resource {
    /// Organizations.
    #[value(alias = "organization")]
    Organizations,
    /// Users.
    #[value(alias = "user")]
    Users,
    /// Projects.
    #[value(alias = "project")]
    Projects,
    /// Repositories.
    #[value(alias = "repository", alias = "repo")]
    Repositories,
    /// Connections.
    #[value(alias = "connection")]
    Connections,
    /// Tasks.
    #[value(alias = "task")]
    Tasks,
    /// Groups.
    #[value(alias = "group")]
    Groups,
}

impl Resource {
    pub(crate) fn path(&self) -> &'static str {
        match self {
            Self::Organizations => "organizations",
            Self::Users => "users",
            Self::Projects => "projects",
            Self::Repositories => "repositories",
            Self::Connections => "connections",
            Self::Tasks => "tasks",
            Self::Groups => "groups",
        }
    }

    /// Returns the singular name used in resource-scoped API paths.
    pub(crate) fn singular(&self) -> &'static str {
        match self {
            Self::Organizations => "organization",
            Self::Users => "user",
            Self::Projects => "project",
            Self::Repositories => "repository",
            Self::Connections => "connection",
            Self::Tasks => "task",
            Self::Groups => "group",
        }
    }
}

/// Arguments shared by resource reads and lists.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Resource type to read.
    pub(crate) resource: Resource,
    /// Read one resource by ID. Omit to list matching resources.
    #[arg(long)]
    pub(crate) id: Option<Uuid>,
    /// Restrict projects, connections, or groups to this organization.
    #[arg(long)]
    pub(crate) organization_id: Option<Uuid>,
    /// Restrict projects or connections to this user owner, or groups to this direct member.
    #[arg(long)]
    pub(crate) user_id: Option<Uuid>,
    /// Use the selected user as --user-id.
    #[arg(long, conflicts_with = "user_id")]
    pub(crate) mine: bool,
    /// Restrict groups to the direct children of this group.
    #[arg(long)]
    pub(crate) parent_group_id: Option<Uuid>,
    /// Restrict repositories to this project, or connections to this project owner.
    #[arg(long)]
    pub(crate) project_id: Option<Uuid>,
    /// Restrict tasks to this repository.
    #[arg(long)]
    pub(crate) repository_id: Option<Uuid>,
    /// Restrict tasks to a lifecycle state.
    #[arg(long)]
    pub(crate) status: Option<String>,
    /// Restrict projects, repositories, or tasks to a `key` or `key=value` tag.
    #[arg(long)]
    pub(crate) tag: Option<String>,
    /// Restrict connections to a provider kind.
    #[arg(long)]
    pub(crate) provider: Option<String>,
    /// Maximum number of resources to return.
    #[arg(long)]
    pub(crate) limit: Option<u32>,
}

/// Calls the selected API version's resource read or list endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let path = match args.id {
        Some(id) => format!("{}/{}", args.resource.path(), id),
        None => args.resource.path().to_owned(),
    };
    let mut url = client.versioned_endpoint(&path)?;
    let user_id = if args.mine {
        Some(client.require_user(None)?)
    } else {
        args.user_id
    };
    if args.id.is_none() {
        match args.resource {
            Resource::Projects => {
                append_uuid(&mut url, "organization_id", args.organization_id);
                append_uuid(&mut url, "user_id", user_id);
                append_string(&mut url, "tag", args.tag.as_deref());
            }
            Resource::Repositories => {
                append_uuid(&mut url, "project_id", args.project_id);
                append_string(&mut url, "tag", args.tag.as_deref());
            }
            Resource::Connections => {
                append_uuid(&mut url, "organization_id", args.organization_id);
                append_uuid(&mut url, "user_id", user_id);
                append_uuid(&mut url, "project_id", args.project_id);
                append_string(&mut url, "provider", args.provider.as_deref());
                append_string(&mut url, "status", args.status.as_deref());
            }
            Resource::Tasks => {
                append_uuid(&mut url, "repository_id", args.repository_id);
                append_string(&mut url, "status", args.status.as_deref());
                append_string(&mut url, "tag", args.tag.as_deref());
            }
            Resource::Groups => {
                append_uuid(&mut url, "organization_id", args.organization_id);
                append_uuid(&mut url, "parent_group_id", args.parent_group_id);
                append_uuid(&mut url, "user_id", user_id);
            }
            Resource::Organizations | Resource::Users => {}
        }
        if let Some(limit) = args.limit {
            append_string(&mut url, "limit", Some(&limit.to_string()));
        }
    }
    let response = client.http().get(url).send().await?;
    client.print_response(response).await
}

pub(crate) fn append_uuid(url: &mut url::Url, name: &str, value: Option<Uuid>) {
    if let Some(value) = value {
        append_string(url, name, Some(&value.to_string()));
    }
}

pub(crate) fn append_string(url: &mut url::Url, name: &str, value: Option<&str>) {
    if let Some(value) = value {
        url.query_pairs_mut().append_pair(name, value);
    }
}
