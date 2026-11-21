//! `magentos projects create` implementation.

use clap::{Args as ClapArgs, ValueEnum};
use magentos_contracts::{CreateProjectRequest, OrganizationId, ProjectOwner, UserId};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a project.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable project name.
    #[arg(long)]
    name: String,
    /// Type of principal that exclusively owns the project.
    #[arg(long, value_enum)]
    owner_type: OwnerType,
    /// UUID of the user or organization that owns the project.
    #[arg(long)]
    owner_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Supported project owner principal kinds.
#[derive(Clone, Copy, ValueEnum)]
enum OwnerType {
    /// An organization owns the project.
    Organization,
    /// A user owns the project.
    User,
}

/// Calls the selected API version's project creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let owner = match args.owner_type {
        OwnerType::Organization => ProjectOwner::Organization(OrganizationId(args.owner_id)),
        OwnerType::User => ProjectOwner::User(UserId(args.owner_id)),
    };
    let response = client
        .http()
        .post(client.versioned_endpoint("projects")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "project-create"),
        )
        .json(&CreateProjectRequest {
            name: args.name,
            owner,
        })
        .send()
        .await?;
    client.print_response(response).await
}
