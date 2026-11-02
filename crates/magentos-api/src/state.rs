//! Shared application state injected into route handlers.

use std::env;

use magentos_contracts::ConnectionProvider;
use magentos_domain::ConnectionProviderRegistry;
use magentos_storage::{OAuthProviderConfiguration, SecretCipher, Store};
use sqlx::PgPool;
use url::Url;

use crate::error::ApiError;

/// Dependencies required by API handlers.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) store: Store,
    pub(crate) connection_providers: ConnectionProviderRegistry,
    pub(crate) http: reqwest::Client,
}

impl AppState {
    /// Builds application state from the authoritative PostgreSQL pool.
    pub(crate) fn new(pool: PgPool, secret_cipher: SecretCipher) -> Self {
        Self {
            store: Store::with_secret_cipher(pool, secret_cipher),
            connection_providers: ConnectionProviderRegistry::with_builtin(),
            http: reqwest::Client::new(),
        }
    }

    /// Resolves database-managed OAuth configuration before environment fallback.
    pub(crate) async fn oauth_provider_configuration(
        &self,
        provider: &ConnectionProvider,
    ) -> Result<OAuthProviderConfiguration, ApiError> {
        if let Some(configuration) = self.store.oauth_provider_configuration(provider).await? {
            return Ok(configuration);
        }

        let prefix = format!("MAGENTOS_OAUTH_{}", provider.as_str().to_ascii_uppercase());
        let required = |suffix: &str| {
            env::var(format!("{prefix}_{suffix}")).map_err(|_| {
                ApiError::OAuthConfiguration(format!(
                    "OAuth provider {} is not configured",
                    provider.as_str()
                ))
            })
        };
        let authorization_url = required("AUTHORIZATION_URL")?
            .parse::<Url>()
            .map_err(|error| ApiError::OAuthConfiguration(error.to_string()))?;
        let token_url = required("TOKEN_URL")?
            .parse::<Url>()
            .map_err(|error| ApiError::OAuthConfiguration(error.to_string()))?;
        let redirect_uri = required("REDIRECT_URI")?
            .parse::<Url>()
            .map_err(|error| ApiError::OAuthConfiguration(error.to_string()))?;
        let scopes = required("SCOPES")?
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect();
        Ok(OAuthProviderConfiguration {
            client_id: required("CLIENT_ID")?,
            client_secret: required("CLIENT_SECRET")?,
            authorization_url,
            token_url,
            scopes,
            redirect_uri,
        })
    }
}
