//! `magentos move` implementation: re-parent a group, or move a project or a
//! repository, after previewing what the move would detach.

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{GroupId, OrganizationId, ProjectId, ProjectOwner, RepositoryId, UserId};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// What to move (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Move a group under another group of its organisation, or to its top.
    Group(GroupArgs),
    /// Move a project, with its repositories and tasks, to another owner.
    Project(ProjectArgs),
    /// Move a repository, with its tasks, to another project.
    Repository(RepositoryArgs),
}

/// Arguments for re-parenting a group.
#[derive(ClapArgs)]
#[command(group = clap::ArgGroup::new("parent").required(true).args(["parent_group_id", "top"]))]
pub(crate) struct GroupArgs {
    /// Group to move.
    group_id: Uuid,
    /// Group it moves under, of the same organisation.
    #[arg(long)]
    parent_group_id: Option<Uuid>,
    /// Move it to the top of its organisation.
    #[arg(long)]
    top: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for moving a project.
#[derive(ClapArgs)]
#[command(group = clap::ArgGroup::new("owner").required(true).args(["organization_id", "user_id"]))]
pub(crate) struct ProjectArgs {
    /// Project to move.
    project_id: Uuid,
    /// Organisation that owns it from now on.
    #[arg(long)]
    organization_id: Option<Uuid>,
    /// User who owns it from now on.
    #[arg(long)]
    user_id: Option<Uuid>,
    #[command(flatten)]
    how: How,
}

/// Arguments for moving a repository.
#[derive(ClapArgs)]
pub(crate) struct RepositoryArgs {
    /// Repository to move.
    repository_id: Uuid,
    /// Project it belongs to from now on.
    #[arg(long)]
    project_id: Uuid,
    #[command(flatten)]
    how: How,
}

/// Whether to look first, and whether to detach what the new place may not use.
#[derive(ClapArgs)]
pub(crate) struct How {
    /// Print what the move would detach or what blocks it, and change nothing.
    #[arg(long, conflicts_with = "force")]
    preview: bool,
    /// Detach the connections, tracker links, and dependencies the new place
    /// may not use, rather than refusing.
    #[arg(long)]
    force: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs the move, or prints its preview.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Group(args) => {
                let operation = Operation::MoveGroup {
                    group_id: GroupId(args.group_id),
                    parent_group_id: args.parent_group_id.map(GroupId),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Project(args) => {
                let project_id = ProjectId(args.project_id);
                let owner = match (args.organization_id, args.user_id) {
                    (Some(id), _) => ProjectOwner::Organization(OrganizationId(id)),
                    (None, Some(id)) => ProjectOwner::User(UserId(id)),
                    (None, None) => unreachable!("clap requires an owner"),
                };
                if args.how.preview {
                    let report = client
                        .api()
                        .preview_project_move(project_id, &owner)
                        .await?;
                    println!("{}", serde_json::to_string(&report)?);
                    return Ok(());
                }
                let operation = Operation::MoveProject {
                    project_id,
                    owner,
                    force: args.how.force,
                };
                client
                    .run_operation(operation, args.how.idempotency_key)
                    .await
            }
            Self::Repository(args) => {
                let repository_id = RepositoryId(args.repository_id);
                let project_id = ProjectId(args.project_id);
                if args.how.preview {
                    let report = client
                        .api()
                        .preview_repository_move(repository_id, project_id)
                        .await?;
                    println!("{}", serde_json::to_string(&report)?);
                    return Ok(());
                }
                let operation = Operation::MoveRepository {
                    repository_id,
                    project_id,
                    force: args.how.force,
                };
                client
                    .run_operation(operation, args.how.idempotency_key)
                    .await
            }
        }
    }
}
