//! `magentos connections create` implementation.

use std::io::Read;

use clap::{Args as ClapArgs, ValueEnum};
use magentos_contracts::{
    ConnectionAuthMethod, ConnectionOwner, ConnectionProvider, CreateConnectionRequest,
    OrganizationId, ProjectId, UserId,
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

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
    /// Provider kind registered by the API, such as `github` or `generic_git`.
    #[arg(long)]
    provider: String,
    /// Credential method for the selected provider.
    #[arg(long, value_enum)]
    auth_method: AuthMethod,
    /// Provider-specific non-secret JSON configuration.
    #[arg(long, default_value = "{}")]
    provider_config: String,
    /// Read credential material from standard input rather than command-line arguments.
    #[arg(long)]
    credential_stdin: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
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
    let auth_method = match args.auth_method {
        AuthMethod::OAuth => ConnectionAuthMethod::OAuth,
        AuthMethod::PersonalAccessToken => ConnectionAuthMethod::PersonalAccessToken,
        AuthMethod::Public => ConnectionAuthMethod::Public,
        AuthMethod::HttpsToken => ConnectionAuthMethod::HttpsToken,
        AuthMethod::SshKey => ConnectionAuthMethod::SshKey,
    };
    let credential = if args.credential_stdin {
        let mut credential = String::new();
        std::io::stdin().read_to_string(&mut credential)?;
        Some(clean_credential(auth_method, credential))
    } else {
        None
    };
    let owner = match args.owner_type {
        OwnerType::User => ConnectionOwner::User(UserId(args.owner_id)),
        OwnerType::Organization => ConnectionOwner::Organization(OrganizationId(args.owner_id)),
        OwnerType::Project => ConnectionOwner::Project(ProjectId(args.owner_id)),
    };
    let provider = ConnectionProvider::new(args.provider)?;
    let provider_config = serde_json::from_str(&args.provider_config)?;
    let response = client
        .http()
        .post(client.versioned_endpoint("connections")?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "connection-create"),
        )
        .json(&CreateConnectionRequest {
            owner,
            provider,
            auth_method,
            name: args.name,
            provider_config,
            credential,
        })
        .send()
        .await?;
    client.print_response(response).await
}

/// Removes the whitespace a shell adds around a secret piped to standard input.
///
/// PowerShell, for one, ends every piped string with a line break, and a token
/// carrying one cannot be sent in an HTTP header. A private key is multi-line
/// text and is left exactly as read.
fn clean_credential(auth_method: ConnectionAuthMethod, raw: String) -> String {
    match auth_method {
        ConnectionAuthMethod::SshKey => raw,
        _ => raw.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::ConnectionAuthMethod;

    use super::clean_credential;

    #[test]
    fn a_piped_token_loses_the_line_break_a_shell_adds() {
        for raw in ["ghp_abc\n", "ghp_abc\r\n", "  ghp_abc \r\n", "ghp_abc"] {
            assert_eq!(
                clean_credential(ConnectionAuthMethod::PersonalAccessToken, raw.to_owned()),
                "ghp_abc",
                "{raw:?}"
            );
        }
    }

    #[test]
    fn a_private_key_is_left_exactly_as_read() {
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n";

        assert_eq!(
            clean_credential(ConnectionAuthMethod::SshKey, key.to_owned()),
            key
        );
    }
}
