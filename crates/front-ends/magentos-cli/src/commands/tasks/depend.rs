//! `magentos tasks depend`, `undepend`, and `dependencies` implementations.

use clap::Args as ClapArgs;
use magentos_contracts::{ListDependenciesQuery, ProjectId, RepositoryId, TaskId};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for making a task wait on another, or stop waiting
/// (operator token required).
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task that waits.
    #[arg(long)]
    task_id: Uuid,
    /// Task it waits on, of the same project.
    #[arg(long)]
    on: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for listing dependencies (operator token required).
#[derive(ClapArgs)]
pub(crate) struct ListArgs {
    /// Only the dependencies of this project's tasks.
    #[arg(long)]
    project_id: Option<Uuid>,
    /// Only the dependencies of this repository's tasks.
    #[arg(long)]
    repository_id: Option<Uuid>,
}

/// Adds the dependency, or removes it when `remove`, and prints it.
pub(crate) async fn run(client: &ApiClient, args: Args, remove: bool) -> Result<(), CliError> {
    let (task_id, depends_on) = (TaskId(args.task_id), TaskId(args.on));
    let operation = if remove {
        Operation::RemoveDependency {
            task_id,
            depends_on,
        }
    } else {
        Operation::AddDependency {
            task_id,
            depends_on,
        }
    };
    client.run_operation(operation, args.idempotency_key).await
}

/// Prints the dependencies in scope and the tasks they name.
pub(crate) async fn list(client: &ApiClient, args: ListArgs) -> Result<(), CliError> {
    let query = ListDependenciesQuery {
        project_id: args.project_id.map(ProjectId),
        repository_id: args.repository_id.map(RepositoryId),
    };
    let dependencies = client.api().list_dependencies(&query).await?;
    println!("{}", serde_json::to_string(&dependencies)?);
    Ok(())
}
