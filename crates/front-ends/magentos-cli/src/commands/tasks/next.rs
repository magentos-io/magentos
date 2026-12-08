//! `magentos tasks next` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{NextTaskRequest, RepositoryId};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for claiming the next eligible task (agent token required).
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Requested lease duration; omitted, the project's cap.
    #[arg(long)]
    lease_seconds: Option<u32>,
    /// Only claim a task of this repository.
    #[arg(long)]
    repository_id: Option<Uuid>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Claims the next task and prints its lease and detail, or `claimed: null`.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let key = idempotency_key(args.idempotency_key, "task-next");
    let next = client
        .api()
        .next_task(
            &NextTaskRequest {
                requested_lease_seconds: args.lease_seconds,
                repository_id: args.repository_id.map(RepositoryId),
                proxied_repositories_only: false,
            },
            &key,
        )
        .await?;
    println!("{}", serde_json::to_string(&next)?);
    Ok(())
}
