//! `magentos tasks update` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{TaskId, UpdateTaskRequest, validate_update_task};
use uuid::Uuid;

use super::DescriptionArgs;
use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for changing what a task asks for.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Task to change.
    #[arg(long)]
    task_id: Uuid,
    /// New concise work description.
    #[arg(long)]
    title: Option<String>,
    #[command(flatten)]
    description: DescriptionArgs,
    /// New urgency from -100 to 100; higher is more urgent.
    #[arg(long, allow_negative_numbers = true)]
    priority: Option<i32>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's task update endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let request = UpdateTaskRequest {
        title: args.title,
        description: args.description.read()?,
        priority: args.priority,
    };
    validate_update_task(&request)?;
    let key = idempotency_key(args.idempotency_key, "task-update");
    let task = client
        .api()
        .update_task(TaskId(args.task_id), &request, &key)
        .await?;
    println!("{}", serde_json::to_string(&task)?);
    Ok(())
}
