//! `magentos connections oauth` implementation.

use std::time::Duration;

use clap::{Args as ClapArgs, ValueEnum};
use magentos_client::oauth::{DEFAULT_CALLBACK_PORT, Loopback, open_browser};
use magentos_contracts::{
    CompleteOAuthConnectionRequest, ConnectionOwner, ConnectionProvider, OAuthClient,
    OrganizationId, ProjectId, StartOAuthConnectionRequest, StartOAuthConnectionResponse, UserId,
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, ensure_success},
    error::CliError,
};

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);

/// Arguments for authorizing an OAuth connection.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Human-readable connection name.
    #[arg(long)]
    name: String,
    /// Principal type that owns the connection.
    #[arg(long, value_enum)]
    owner_type: OwnerType,
    /// UUID of the user, organization, or project that owns the connection.
    #[arg(long)]
    owner_id: Uuid,
    /// Provider kind registered by the API, such as `github`.
    #[arg(long)]
    provider: String,
    /// Provider-specific non-secret JSON configuration.
    #[arg(long, default_value = "{}")]
    provider_config: String,
}

/// Supported connection owner kinds.
#[derive(Clone, Copy, ValueEnum)]
enum OwnerType {
    /// A user owns the connection.
    User,
    /// An organization owns the connection.
    Organization,
    /// A project owns the connection.
    Project,
}

/// Starts a local callback listener, opens the provider URL, and completes OAuth.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let loopback = Loopback::bind(DEFAULT_CALLBACK_PORT).await?;

    let owner = match args.owner_type {
        OwnerType::User => ConnectionOwner::User(UserId(args.owner_id)),
        OwnerType::Organization => ConnectionOwner::Organization(OrganizationId(args.owner_id)),
        OwnerType::Project => ConnectionOwner::Project(ProjectId(args.owner_id)),
    };
    let provider = ConnectionProvider::new(args.provider)?;
    let provider_config = serde_json::from_str(&args.provider_config)?;
    let response = ensure_success(
        client
            .http()
            .post(client.versioned_endpoint("connections/oauth/authorize")?)
            .json(&StartOAuthConnectionRequest {
                owner,
                provider,
                name: args.name,
                provider_config,
                client: OAuthClient::Cli,
            })
            .send()
            .await?,
    )
    .await?
    .json::<StartOAuthConnectionResponse>()
    .await?;

    println!(
        "Open this URL to authorize the connection:\n{}",
        response.authorization_url
    );
    if let Err(error) = open_browser(response.authorization_url.as_str()) {
        eprintln!("Could not open the browser automatically: {error}");
    }

    let callback = loopback
        .wait(CALLBACK_TIMEOUT)
        .await
        .map_err(|error| CliError::OAuth(error.to_string()))?;

    let response = client
        .http()
        .post(client.versioned_endpoint("connections/oauth/complete")?)
        .json(&CompleteOAuthConnectionRequest {
            state: callback.state,
            code: callback.code,
        })
        .send()
        .await?;
    client.print_response(response).await
}
