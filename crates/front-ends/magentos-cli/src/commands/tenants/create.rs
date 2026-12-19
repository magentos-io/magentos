//! `magentos tenants create` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::{CreateTenantRequest, validate_create_tenant};

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Arguments for creating a tenant.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Short name for addresses: lower-case letters, digits, and dashes.
    #[arg(long)]
    slug: String,
    /// Human-readable tenant name.
    #[arg(long)]
    name: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Calls the selected API version's tenant creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let request = CreateTenantRequest {
        slug: args.slug,
        name: args.name,
    };
    validate_create_tenant(&request)?;
    let response = client
        .http()
        .post(client.versioned_endpoint("tenants")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "tenant-create"),
        )
        .json(&request)
        .send()
        .await?;
    client.print_response(response).await
}
