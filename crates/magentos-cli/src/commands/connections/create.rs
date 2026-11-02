//! `magentos connections create` implementation.

use std::io::Read;

use clap::{Args as ClapArgs, ValueEnum};
use magentos_contracts::{
    ConnectionAuthMethod, ConnectionOwner, ConnectionProvider, CreateConnectionRequest,
    OrganizationId, ProjectId, UserId,
};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Arguments for creating a connection.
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
    /// Provider supplying the connection.
    #[arg(long, value_enum)]
    provider: Provider,
    /// Credential method for the selected provider.
    #[arg(long, value_enum)]
    auth_method: AuthMethod,
    /// Read credential material from standard input rather than command-line arguments.
    #[arg(long)]
    credential_stdin: bool,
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

/// Supported connection providers.
#[derive(Clone, Copy, ValueEnum)]
enum Provider {
    /// GitHub.
    Github,
    /// GitLab.
    Gitlab,
    /// Generic Git.
    GenericGit,
}

/// Supported credential methods.
#[derive(Clone, Copy, ValueEnum)]
enum AuthMethod {
    /// OAuth tokens.
    OAuth,
    /// A provider personal access token.
    PersonalAccessToken,
    /// Public Git access.
    Public,
    /// Generic Git HTTPS token.
    HttpsToken,
    /// Generic Git SSH private key.
    SshKey,
}

/// Calls the selected API version's connection creation endpoint.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let credential = if args.credential_stdin {
        let mut credential = String::new();
        std::io::stdin().read_to_string(&mut credential)?;
        Some(credential)
    } else {
        None
    };
    let owner = match args.owner_type {
        OwnerType::User => ConnectionOwner::User(UserId(args.owner_id)),
        OwnerType::Organization => ConnectionOwner::Organization(OrganizationId(args.owner_id)),
        OwnerType::Project => ConnectionOwner::Project(ProjectId(args.owner_id)),
    };
    let provider = match args.provider {
        Provider::Github => ConnectionProvider::Github,
        Provider::Gitlab => ConnectionProvider::Gitlab,
        Provider::GenericGit => ConnectionProvider::GenericGit,
    };
    let auth_method = match args.auth_method {
        AuthMethod::OAuth => ConnectionAuthMethod::OAuth,
        AuthMethod::PersonalAccessToken => ConnectionAuthMethod::PersonalAccessToken,
        AuthMethod::Public => ConnectionAuthMethod::Public,
        AuthMethod::HttpsToken => ConnectionAuthMethod::HttpsToken,
        AuthMethod::SshKey => ConnectionAuthMethod::SshKey,
    };
    let response = client
        .http()
        .post(client.versioned_endpoint("connections")?)
        .json(&CreateConnectionRequest {
            owner,
            provider,
            auth_method,
            name: args.name,
            credential,
        })
        .send()
        .await?;
    client.print_response(response).await
}
