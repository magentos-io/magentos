//! `magentos repositories update` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{UpdateRepositoryRequest, validate_update_repository};
use url::Url;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for changing a repository (operator token required).
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Repository to change.
    #[arg(long)]
    repository_id: Uuid,
    /// New name, unique within the project.
    #[arg(long)]
    name: Option<String>,
    /// New Git remote URL.
    #[arg(long)]
    git_remote_url: Option<Url>,
    /// Branch changes integrate into, such as `main` or `refs/heads/main`.
    #[arg(long)]
    default_ref: Option<String>,
    /// Approvals a change needs before the worker merges it.
    #[arg(long)]
    required_approvals: Option<u32>,
    /// How the worker merges: `merge`, `squash`, or `rebase`.
    #[arg(long)]
    merge_method: Option<String>,
    /// The environment its tasks run with unless a task names one, such as
    /// `test`; an empty value clears it.
    #[arg(long)]
    agent_environment: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's repository update endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let request = UpdateRepositoryRequest {
        name: args.name,
        git_remote_url: args.git_remote_url,
        default_ref: args.default_ref,
        required_approvals: args.required_approvals,
        merge_method: args.merge_method,
        agent_environment: args.agent_environment,
    };
    validate_update_repository(&request)?;
    let response = client
        .http()
        .patch(client.versioned_endpoint(&format!("repositories/{}", args.repository_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "repository-update"),
        )
        .json(&request)
        .send()
        .await?;
    client.print_response(response).await
}
