//! `magentos projects placement-policy` and `set-placement-policy`.

use std::path::PathBuf;

use clap::Args as ClapArgs;
use magentos_contracts::{PlacementPolicy, validate_placement_policy};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for reading a project's placement policy.
#[derive(ClapArgs)]
pub(crate) struct GetArgs {
    /// Project whose policy to show.
    #[arg(long)]
    project_id: Uuid,
}

/// Arguments for setting a project's placement policy.
#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    /// Project whose policy to set.
    #[arg(long)]
    project_id: Uuid,
    /// The policy, as TOML (see docs/PLACEMENT.md). Fields left out take
    /// their defaults.
    #[arg(long)]
    file: PathBuf,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Prints the project's latest policy, or the defaults as version 0.
pub(crate) async fn get(client: &ApiClient, args: GetArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint(&format!("projects/{}/placement-policy", args.project_id))?)
        .send()
        .await?;
    client.print_response(response).await
}

/// Reads the policy from its file, checks it, and sets it.
pub(crate) async fn set(client: &ApiClient, args: SetArgs) -> Result<(), CliError> {
    let text = std::fs::read_to_string(&args.file)
        .map_err(|error| CliError::Context(format!("{}: {error}", args.file.display())))?;
    let policy: PlacementPolicy = toml::from_str(&text)
        .map_err(|error| CliError::Context(format!("{}: {error}", args.file.display())))?;
    validate_placement_policy(&policy)?;
    let response = client
        .http()
        .put(client.versioned_endpoint(&format!("projects/{}/placement-policy", args.project_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "placement-policy-set"),
        )
        .json(&policy)
        .send()
        .await?;
    client.print_response(response).await
}
