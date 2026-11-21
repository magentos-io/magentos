//! Identity providers people sign in through.
//!
//! The deployment's providers come from a TOML file named by
//! `MAGENTOS_IDENTITY_PROVIDERS_FILE`, read once at startup and reconciled
//! into `identity_providers` by slug, so a provider keeps its id across
//! restarts. Client secrets never enter the file or the database: the file
//! names the variable or file that holds each.
//!
//! ```toml
//! [[providers]]
//! slug = "dex"
//! name = "Dex"
//! issuer = "http://127.0.0.1:5556/dex"
//! client_id = "magentos"
//! client_secret_env = "MAGENTOS_DEX_CLIENT_SECRET"
//! provisioning = "invite_only"   # or "jit"
//! ```

use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};

use openidconnect::{
    ClientId, ClientSecret, IssuerUrl, RedirectUrl,
    core::{CoreClient, CoreProviderMetadata},
    reqwest,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use thiserror::Error;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::db;

/// How long a provider's discovery document and keys are trusted before
/// they are fetched again.
const DISCOVERY_TTL: Duration = Duration::from_secs(60 * 60);
/// How long a call to a provider may take.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(10);
const RECONCILE_OPERATION: &str = "identity_providers.reconcile";

/// Why the providers file cannot be used.
#[derive(Debug, Error)]
pub enum ProvidersError {
    /// The file could not be read.
    #[error("reading the providers file: {0}")]
    Read(#[from] std::io::Error),
    /// The file is not valid TOML of the expected shape.
    #[error("the providers file is not valid: {0}")]
    Parse(#[from] toml::de::Error),
    /// One provider is not usable.
    #[error("provider {slug:?}: {reason}")]
    Invalid {
        /// The provider's slug.
        slug: String,
        /// What is wrong.
        reason: String,
    },
    /// The database failed.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

/// Whether a first sign-in may create an account.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provisioning {
    /// Only invited people sign in.
    #[default]
    InviteOnly,
    /// Anyone the provider vouches for gets an account on first sign-in.
    Jit,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvidersFile {
    #[serde(default)]
    providers: Vec<ProviderEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderEntry {
    slug: String,
    name: String,
    issuer: String,
    client_id: String,
    client_secret_env: Option<String>,
    client_secret_file: Option<String>,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    provisioning: Provisioning,
    /// Treat the provider's emails as verified even when it does not say so.
    #[serde(default)]
    trust_email: bool,
    #[serde(default = "enabled")]
    enabled: bool,
}

fn enabled() -> bool {
    true
}

/// What is stored of a provider; never its secret.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProviderConfig {
    /// The issuer, whose discovery document describes the provider.
    pub issuer: String,
    /// This deployment's client id at the provider.
    pub client_id: String,
    /// Scopes asked for besides `openid`; `email` and `profile` by default.
    pub scopes: Vec<String>,
    /// Whether a first sign-in may create an account.
    pub provisioning: Provisioning,
    /// Whether its emails count as verified without its say.
    pub trust_email: bool,
}

/// A provider ready for sign-ins.
#[derive(Clone, Debug)]
pub struct Provider {
    /// Stable id, the `idp` of its users' access tokens.
    pub id: Uuid,
    /// The name in URLs, such as `dex`.
    pub slug: String,
    /// The name shown on sign-in pages.
    pub name: String,
    /// Where and how to reach it.
    pub config: ProviderConfig,
    /// The client secret, absent for a public client.
    client_secret: Option<String>,
}

/// The providers of the deployment, and what discovery found about each.
pub struct Providers {
    providers: Vec<Provider>,
    http: reqwest::Client,
    discovered: RwLock<HashMap<Uuid, (tokio::time::Instant, CoreProviderMetadata)>>,
}

/// What the sign-in flow needs of a provider: its client, and how to call it.
pub struct ProviderClient {
    /// The OIDC client, its redirect set to the service's callback.
    pub client: CoreClient<
        openidconnect::EndpointSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointMaybeSet,
        openidconnect::EndpointMaybeSet,
    >,
    /// The HTTP client for its endpoints, which follows no redirect.
    pub http: reqwest::Client,
}

impl Providers {
    /// Providers of `providers`, calling them with a client that follows no
    /// redirect.
    pub fn new(providers: Vec<Provider>) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(PROVIDER_TIMEOUT)
            .build()
            .expect("a client without custom TLS always builds");
        Self {
            providers,
            http,
            discovered: RwLock::default(),
        }
    }

    /// No provider: sign-in is off.
    pub fn none() -> Self {
        Self::new(Vec::new())
    }

    /// The enabled providers, in file order.
    pub fn list(&self) -> &[Provider] {
        &self.providers
    }

    /// The enabled provider named `slug`.
    pub fn by_slug(&self, slug: &str) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.slug == slug)
    }

    /// The enabled provider `id`.
    pub fn by_id(&self, id: Uuid) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    /// An OIDC client of `provider` whose redirect is `callback`, from its
    /// discovery document, fetched at most once per [`DISCOVERY_TTL`].
    pub async fn client(
        &self,
        provider: &Provider,
        callback: &str,
    ) -> Result<ProviderClient, String> {
        let metadata = self.metadata(provider).await?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(provider.config.client_id.clone()),
            provider.client_secret.clone().map(ClientSecret::new),
        )
        .set_redirect_uri(
            RedirectUrl::new(callback.to_owned()).map_err(|error| error.to_string())?,
        );
        Ok(ProviderClient {
            client,
            http: self.http.clone(),
        })
    }

    async fn metadata(&self, provider: &Provider) -> Result<CoreProviderMetadata, String> {
        if let Some((fetched, metadata)) = self.discovered.read().await.get(&provider.id)
            && fetched.elapsed() < DISCOVERY_TTL
        {
            return Ok(metadata.clone());
        }
        let issuer =
            IssuerUrl::new(provider.config.issuer.clone()).map_err(|error| error.to_string())?;
        let metadata = CoreProviderMetadata::discover_async(issuer, &self.http)
            .await
            .map_err(|error| format!("discovering {}: {error}", provider.config.issuer))?;
        self.discovered
            .write()
            .await
            .insert(provider.id, (tokio::time::Instant::now(), metadata.clone()));
        Ok(metadata)
    }
}

/// Reads the providers file at `path`, resolving each secret through
/// `lookup` (variables) and the file system, then records the providers in
/// the database by slug. Providers absent from the file are disabled.
/// Returns the enabled ones.
pub async fn load(
    pool: &PgPool,
    path: Option<&Path>,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<Arc<Providers>, ProvidersError> {
    let entries = match path {
        Some(path) => toml::from_str::<ProvidersFile>(&std::fs::read_to_string(path)?)?.providers,
        None => Vec::new(),
    };
    let mut providers = Vec::new();
    let mut transaction = db::begin_change(pool, RECONCILE_OPERATION, None).await?;
    let mut slugs = Vec::new();
    for entry in entries {
        let invalid = |reason: &str| ProvidersError::Invalid {
            slug: entry.slug.clone(),
            reason: reason.to_owned(),
        };
        if slugs.contains(&entry.slug) {
            return Err(invalid("appears twice"));
        }
        slugs.push(entry.slug.clone());
        IssuerUrl::new(entry.issuer.clone()).map_err(|_| invalid("issuer must be a URL"))?;
        if entry.client_id.trim().is_empty() {
            return Err(invalid("client_id must be set"));
        }
        let client_secret = match (&entry.client_secret_env, &entry.client_secret_file) {
            (Some(_), Some(_)) => {
                return Err(invalid(
                    "set client_secret_env or client_secret_file, not both",
                ));
            }
            (Some(variable), None) => Some(
                lookup(variable)
                    .map(|secret| secret.trim().to_owned())
                    .filter(|secret| !secret.is_empty())
                    .ok_or_else(|| invalid(&format!("{variable} must hold the client secret")))?,
            ),
            (None, Some(file)) => Some(
                std::fs::read_to_string(file)
                    .map(|secret| secret.trim().to_owned())
                    .map_err(|_| invalid("client_secret_file cannot be read"))?,
            ),
            (None, None) => None,
        };
        let scopes = if entry.scopes.is_empty() {
            vec!["email".to_owned(), "profile".to_owned()]
        } else {
            entry.scopes
        };
        let config = ProviderConfig {
            issuer: entry.issuer,
            client_id: entry.client_id,
            scopes,
            provisioning: entry.provisioning,
            trust_email: entry.trust_email,
        };
        // An unchanged provider updates nothing and returns no row.
        let changed: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO identity_providers (id, slug, name, kind, enabled, managed_by, config)
             VALUES ($1, $2, $3, 'oidc', $4, 'config', $5)
             ON CONFLICT (slug) DO UPDATE
                SET name = EXCLUDED.name, enabled = EXCLUDED.enabled, config = EXCLUDED.config,
                    updated_at = now()
                WHERE (identity_providers.name, identity_providers.enabled, identity_providers.config)
                    IS DISTINCT FROM (EXCLUDED.name, EXCLUDED.enabled, EXCLUDED.config)
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(&entry.slug)
        .bind(&entry.name)
        .bind(entry.enabled)
        .bind(sqlx::types::Json(&config))
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|error| match &error {
            sqlx::Error::Database(database) if database.is_check_violation() => {
                invalid("slug must be lower-case letters, digits, and dashes")
            }
            _ => ProvidersError::Database(error),
        })?;
        let id = match changed {
            Some(id) => id,
            None => {
                sqlx::query_scalar("SELECT id FROM identity_providers WHERE slug = $1")
                    .bind(&entry.slug)
                    .fetch_one(&mut *transaction)
                    .await?
            }
        };
        if entry.enabled {
            providers.push(Provider {
                id,
                slug: entry.slug,
                name: entry.name,
                config,
                client_secret,
            });
        }
    }
    sqlx::query(
        "UPDATE identity_providers SET enabled = FALSE, updated_at = now()
         WHERE managed_by = 'config' AND enabled AND slug <> ALL($1)",
    )
    .bind(&slugs)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Arc::new(Providers::new(providers)))
}
