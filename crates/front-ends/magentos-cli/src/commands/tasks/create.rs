//! `magentos tasks create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{
    AgentId, ConnectionId, CreateTaskRequest, RepositoryId, TaskExternalLinkRequest,
    validate_create_task,
};
use url::Url;
use uuid::Uuid;

use super::DescriptionArgs;
use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a task.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Repository containing the task baseline.
    #[arg(long)]
    repository_id: Uuid,
    /// Concise work description.
    #[arg(long)]
    title: String,
    /// Immutable Git SHA-1 or SHA-256 baseline.
    #[arg(long)]
    base_sha: String,
    #[command(flatten)]
    description: DescriptionArgs,
    /// Urgency from -100 to 100; higher is more urgent. Defaults to 0.
    #[arg(long, allow_negative_numbers = true)]
    priority: Option<i32>,
    /// Connection used to reach the external tracker; requires `--external-id`.
    #[arg(long, requires = "external_id")]
    external_connection_id: Option<Uuid>,
    /// Ticket identifier in the external tracker; requires a connection.
    #[arg(long, requires = "external_connection_id")]
    external_id: Option<String>,
    /// Human-facing ticket URL; requires `--external-id`.
    #[arg(long, requires = "external_id")]
    external_url: Option<Url>,
    /// The only agent that may take the task; it is told at once.
    #[arg(long)]
    assigned_agent_id: Option<Uuid>,
    /// The environment the task runs with, such as `test`, instead of its
    /// repository's.
    #[arg(long)]
    environment: Option<String>,
    /// Make this a subtask of another task of the same repository. The parent
    /// is not claimable until its subtasks finish.
    #[arg(long)]
    parent: Option<Uuid>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's task creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let request = CreateTaskRequest {
        parent_task_id: args.parent.map(magentos_contracts::TaskId),
        kind: None,
        assigned_agent_id: args.assigned_agent_id.map(AgentId),
        repository_id: RepositoryId(args.repository_id),
        title: args.title,
        base_sha: args.base_sha,
        description: args.description.read()?,
        priority: args.priority,
        external_link: args.external_connection_id.zip(args.external_id).map(
            |(connection_id, external_id)| TaskExternalLinkRequest {
                connection_id: ConnectionId(connection_id),
                external_id,
                url: args.external_url,
            },
        ),
        environment: args
            .environment
            .map(magentos_contracts::EnvironmentName::new)
            .transpose()?,
    };
    validate_create_task(&request)?;
    let response = client
        .http()
        .post(client.versioned_endpoint("tasks")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "task-create"),
        )
        .json(&request)
        .send()
        .await?;
    client.print_response(response).await
}
