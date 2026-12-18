//! Shared application state injected into route handlers.

use magentos_contracts::{ConnectionId, ConnectionProvider, OAuthClient};
use magentos_domain::{BaseUrlPolicy, ConnectionProviderRegistry};
use magentos_providers::{
    EnvironmentTargetAdapter, EnvironmentTargetRegistry, GitHostAdapter, GitHostRegistry,
    SecretStore, TrackerAdapter, TrackerContext, TrackerRegistry,
};
use magentos_storage::{OAuthProviderConfiguration, SecretCipher, Store};
use sqlx::PgPool;
use std::sync::Arc;
use tokio::sync::watch;
use url::Url;

use crate::{
    attempt_feed::AttemptFeed, auth::Authenticator, change_feed::ChangeFeed, error::ApiError,
    git::Mirrors,
};

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) store: Store,
    pub(crate) connection_providers: ConnectionProviderRegistry,
    pub(crate) trackers: TrackerRegistry,
    pub(crate) git_hosts: GitHostRegistry,
    pub(crate) environment_targets: EnvironmentTargetRegistry,
    pub(crate) http: reqwest::Client,
    /// Turns bearer tokens into verified claims, with the identity service.
    pub(crate) authenticator: Arc<Authenticator>,
    /// Where `/identity` is forwarded, when the API fronts the identity service.
    pub(crate) identity_url: Option<Url>,
    /// Calls the identity service for `/identity`, following no redirect: a
    /// sign-in's redirects are the browser's to follow.
    pub(crate) identity_http: reqwest::Client,
    /// Where `/analytics` is forwarded, when the deployment runs the
    /// analytics service.
    pub(crate) analytics_url: Option<Url>,
    pub(crate) change_feed: ChangeFeed,
    pub(crate) attempt_feed: AttemptFeed,
    /// The Git proxy's mirrors, when the proxy is enabled.
    pub(crate) git_mirrors: Option<Arc<Mirrors>>,
    /// Whether operators may open the web shell (see [`AppState::with_shell`]).
    pub(crate) shell_enabled: bool,
    /// The vault holding the values of scoped secrets; none disables them.
    pub(crate) secrets: Option<Arc<dyn SecretStore>>,
    /// Where the `MAGENTOS_OAUTH_*` fallback settings are read.
    pub(crate) oauth_environment: OAuthEnvironment,
    /// The language packs, presets, and tools: the built-in ones and those an
    /// operator placed in `kits_dir`. Replaced whole on reload.
    pub(crate) catalog:
        std::sync::Arc<std::sync::RwLock<std::sync::Arc<magentos_domain::catalog::Catalog>>>,
    /// The directory of the operator's catalog documents, if the deployment
    /// has one (`MAGENTOS_KITS_DIR`).
    pub(crate) kits_dir: Option<std::path::PathBuf>,
}

/// Reads one `MAGENTOS_OAUTH_*` variable: the process environment in a
/// server, nothing in tests, so a developer's `.env`, which `sqlx::test`
/// loads, cannot configure the apps a test expects to be missing.
#[derive(Clone)]
pub(crate) struct OAuthEnvironment(Arc<Lookup>);

type Lookup = dyn Fn(&str) -> Option<String> + Send + Sync;

impl OAuthEnvironment {
    /// The process environment.
    pub(crate) fn process() -> Self {
        Self(Arc::new(|name| std::env::var(name).ok()))
    }

    /// No variable at all.
    pub(crate) fn empty() -> Self {
        Self(Arc::new(|_| None))
    }

    /// A variable's value; one that is set but empty, as Compose passes an
    /// unset one, is absent.
    fn read(&self, name: &str) -> Option<String> {
        (self.0)(name).filter(|value| !value.is_empty())
    }
}

/// A connection resolved for a tracker call: its adapter and decrypted credentials.
pub(crate) struct TrackerConnection {
    pub(crate) adapter: Arc<dyn TrackerAdapter>,
    pub(crate) context: TrackerContext,
}

/// A connection resolved for a Git host call: its adapter and decrypted credentials.
pub(crate) struct GitHostConnection {
    pub(crate) adapter: Arc<dyn GitHostAdapter>,
    pub(crate) context: TrackerContext,
}

/// A connection resolved for an environment sync: its adapter and decrypted
/// credentials.
pub(crate) struct EnvironmentTargetConnection {
    pub(crate) adapter: Arc<dyn EnvironmentTargetAdapter>,
    pub(crate) context: TrackerContext,
}

impl AppState {
    /// Builds application state with the strict tracker host policy and the
    /// test identity service. Nothing shuts it down.
    #[cfg(test)]
    pub(crate) fn new(pool: PgPool, secret_cipher: SecretCipher) -> Self {
        Self::with_policy(
            pool,
            secret_cipher,
            BaseUrlPolicy::default(),
            crate::routes::test_identity().authenticator(),
            watch::channel(false).1,
        )
        .without_oauth_environment()
    }

    /// Builds application state from the authoritative PostgreSQL pool.
    ///
    /// `tracker_policy` governs both connection validation and the hosts the
    /// tracker transport may reach. Open change log streams end when
    /// `shutdown` turns true, so that the server can drain. Must be called
    /// inside a Tokio runtime: it starts the change log listener.
    pub(crate) fn with_policy(
        pool: PgPool,
        secret_cipher: SecretCipher,
        tracker_policy: BaseUrlPolicy,
        authenticator: Arc<Authenticator>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        let store = Store::with_secret_cipher(pool, secret_cipher);
        Self {
            attempt_feed: AttemptFeed::start(store.clone(), shutdown.clone()),
            change_feed: ChangeFeed::start(store.clone(), shutdown),
            store,
            connection_providers: ConnectionProviderRegistry::with_builtin_policy(tracker_policy),
            trackers: TrackerRegistry::with_builtin(tracker_policy),
            git_hosts: GitHostRegistry::with_builtin(tracker_policy),
            environment_targets: EnvironmentTargetRegistry::with_builtin(tracker_policy),
            http: reqwest::Client::new(),
            authenticator,
            identity_url: None,
            identity_http: crate::proxy::client(),
            analytics_url: None,
            git_mirrors: None,
            shell_enabled: false,
            secrets: None,
            oauth_environment: OAuthEnvironment::process(),
            catalog: std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
                magentos_domain::catalog::Catalog::built_in(),
            ))),
            kits_dir: None,
        }
    }

    /// Loads the operator's catalog documents from `dir` on top of the
    /// built-in ones, and again on each reload.
    pub(crate) fn with_kits_dir(mut self, dir: std::path::PathBuf) -> Result<Self, String> {
        self.kits_dir = Some(dir);
        self.reload_catalog()?;
        Ok(self)
    }

    /// The catalog in force.
    pub(crate) fn catalog(&self) -> std::sync::Arc<magentos_domain::catalog::Catalog> {
        self.catalog
            .read()
            .expect("the catalog lock is never held across a panic")
            .clone()
    }

    /// Reads the operator's documents again. The catalog changes only if all
    /// of them load; otherwise the error says why and nothing changes.
    pub(crate) fn reload_catalog(
        &self,
    ) -> Result<std::sync::Arc<magentos_domain::catalog::Catalog>, String> {
        let mut documents = Vec::new();
        if let Some(dir) = &self.kits_dir {
            let mut paths: Vec<_> = std::fs::read_dir(dir)
                .map_err(|error| format!("cannot read {}: {error}", dir.display()))?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == "toml")
                })
                .collect();
            paths.sort();
            for path in paths {
                let text = std::fs::read_to_string(&path)
                    .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
                documents.push((path.display().to_string(), text));
            }
        }
        let sources: Vec<magentos_domain::catalog::Source<'_>> = documents
            .iter()
            .map(|(name, text)| magentos_domain::catalog::Source {
                name,
                text,
                origin: magentos_domain::catalog::Origin::Operator,
            })
            .collect();
        let next = std::sync::Arc::new(
            magentos_domain::catalog::Catalog::built_in()
                .extend(&sources)
                .map_err(|errors| errors.to_string())?,
        );
        *self
            .catalog
            .write()
            .expect("the catalog lock is never held across a panic") = next.clone();
        Ok(next)
    }

    /// Ignores the `MAGENTOS_OAUTH_*` variables: OAuth apps come from the
    /// database only. For tests, which must not depend on the environment.
    pub(crate) fn without_oauth_environment(mut self) -> Self {
        self.oauth_environment = OAuthEnvironment::empty();
        self
    }

    /// Enables the Git proxy, serving the mirrors of `mirrors`.
    pub(crate) fn with_git_mirrors(mut self, mirrors: Arc<Mirrors>) -> Self {
        self.git_mirrors = Some(mirrors);
        self
    }

    /// Forwards `/identity` to the identity service at `url`, so clients and
    /// the browser console reach it through the API's origin.
    pub(crate) fn with_identity_proxy(mut self, url: Url) -> Self {
        self.identity_url = Some(url);
        self
    }

    /// Forwards `/analytics` to the analytics service at `url`.
    pub(crate) fn with_analytics_proxy(mut self, url: Url) -> Self {
        self.analytics_url = Some(url);
        self
    }

    /// Serves environment syncs for the adapter's provider with `adapter`, in
    /// place of the built-in one.
    #[cfg(test)]
    pub(crate) fn with_environment_target(
        mut self,
        adapter: impl magentos_providers::EnvironmentTargetAdapter + 'static,
    ) -> Self {
        self.environment_targets.register(adapter);
        self
    }

    /// Keeps the values of scoped secrets in `store`, which offers them.
    pub(crate) fn with_secrets(mut self, store: Arc<dyn SecretStore>) -> Self {
        self.secrets = Some(store);
        self
    }

    /// The secret store, or the error that says the deployment has none.
    pub(crate) fn secret_store(&self) -> Result<&Arc<dyn SecretStore>, ApiError> {
        self.secrets.as_ref().ok_or(ApiError::SecretsDisabled)
    }

    /// Offers the web shell, a service of its own, to operators.
    pub(crate) fn with_shell(mut self, enabled: bool) -> Self {
        self.shell_enabled = enabled;
        self
    }

    /// Loads a connection's credentials and the adapter that serves its provider.
    ///
    /// The credential is decrypted here and must not outlive the request. No
    /// database transaction is open, so the caller may perform network I/O.
    pub(crate) async fn tracker_connection(
        &self,
        connection_id: ConnectionId,
    ) -> Result<TrackerConnection, ApiError> {
        let credential = self.store.connection_credential(connection_id).await?;
        let adapter = self.trackers.get(credential.provider.as_str())?;
        let context = TrackerContext::new(
            credential.auth_method,
            credential.provider_config.clone(),
            credential.secret().map(str::to_owned),
        );
        Ok(TrackerConnection { adapter, context })
    }

    /// Loads a connection's credentials and the Git host adapter for its provider.
    ///
    /// Same rules as [`tracker_connection`](Self::tracker_connection): the
    /// credential must not outlive the request and no transaction may be open.
    pub(crate) async fn git_host_connection(
        &self,
        connection_id: ConnectionId,
    ) -> Result<GitHostConnection, ApiError> {
        let credential = self.store.connection_credential(connection_id).await?;
        let adapter = self.git_hosts.get(credential.provider.as_str())?;
        let context = TrackerContext::new(
            credential.auth_method,
            credential.provider_config.clone(),
            credential.secret().map(str::to_owned),
        );
        Ok(GitHostConnection { adapter, context })
    }

    /// Loads a connection's credentials and the adapter that holds
    /// environments for its provider.
    ///
    /// Same rules as the other connection helpers: the credential must not
    /// outlive the request and no transaction may be open.
    pub(crate) async fn environment_target_connection(
        &self,
        connection_id: ConnectionId,
    ) -> Result<EnvironmentTargetConnection, ApiError> {
        let credential = self.store.connection_credential(connection_id).await?;
        let adapter = self.environment_targets.get(credential.provider.as_str())?;
        let context = TrackerContext::new(
            credential.auth_method,
            credential.provider_config.clone(),
            credential.secret().map(str::to_owned),
        );
        Ok(EnvironmentTargetConnection { adapter, context })
    }

    /// Resolves database-managed OAuth configuration before environment fallback.
    ///
    /// The command line uses the provider's own configuration. Another client
    /// has settings of its own, because its redirect URI differs and some
    /// providers' apps accept a single callback: they are named like
    /// `github_web` in the database and
    /// `MAGENTOS_OAUTH_GITHUB_WEB_*` in the environment. Its endpoints and
    /// scopes default to the command line's, so only the client id, secret,
    /// and redirect URI must be set.
    pub(crate) async fn oauth_provider_configuration(
        &self,
        provider: &ConnectionProvider,
        client: OAuthClient,
    ) -> Result<OAuthProviderConfiguration, ApiError> {
        let (key, prefix) = match client {
            OAuthClient::Cli => (
                provider.as_str().to_owned(),
                format!("MAGENTOS_OAUTH_{}", provider.as_str().to_ascii_uppercase()),
            ),
            OAuthClient::Web => (
                format!("{}_web", provider.as_str()),
                format!(
                    "MAGENTOS_OAUTH_{}_WEB",
                    provider.as_str().to_ascii_uppercase()
                ),
            ),
        };
        if let Some(configuration) = self.store.oauth_provider_configuration(&key).await? {
            return Ok(configuration);
        }

        let base = format!("MAGENTOS_OAUTH_{}", provider.as_str().to_ascii_uppercase());
        let not_configured = || {
            ApiError::OAuthConfiguration(format!(
                "OAuth provider {} is not configured for the {} client",
                provider.as_str(),
                match client {
                    OAuthClient::Cli => "command line",
                    OAuthClient::Web => "web",
                }
            ))
        };
        let read = |name: String| self.oauth_environment.read(&name);
        let own = |suffix: &str| read(format!("{prefix}_{suffix}")).ok_or_else(not_configured);
        // The endpoints and scopes a second client shares with the first.
        let shared = |suffix: &str| match own(suffix) {
            Ok(value) => Ok(value),
            Err(error) if client == OAuthClient::Cli => Err(error),
            Err(_) => read(format!("{base}_{suffix}")).ok_or_else(not_configured),
        };
        let url = |value: String| {
            value
                .parse::<Url>()
                .map_err(|error| ApiError::OAuthConfiguration(error.to_string()))
        };
        Ok(OAuthProviderConfiguration {
            client_id: own("CLIENT_ID")?,
            client_secret: own("CLIENT_SECRET")?,
            authorization_url: url(shared("AUTHORIZATION_URL")?)?,
            token_url: url(shared("TOKEN_URL")?)?,
            scopes: shared("SCOPES")?
                .split_whitespace()
                .map(ToOwned::to_owned)
                .collect(),
            redirect_uri: url(own("REDIRECT_URI")?)?,
        })
    }

    /// Where a device authorization starts at the provider.
    ///
    /// `MAGENTOS_OAUTH_<PROVIDER>_DEVICE_CODE_URL` names it. Without that, a
    /// provider whose authorization endpoint ends in `/login/oauth/authorize`,
    /// as GitHub's and GitHub Enterprise Server's do, has it beside it at
    /// `/login/device/code`.
    pub(crate) fn device_code_url(
        &self,
        provider: &ConnectionProvider,
        configuration: &OAuthProviderConfiguration,
    ) -> Result<Url, ApiError> {
        let name = format!(
            "MAGENTOS_OAUTH_{}_DEVICE_CODE_URL",
            provider.as_str().to_ascii_uppercase()
        );
        if let Some(value) = self.oauth_environment.read(&name) {
            return value
                .parse()
                .map_err(|error: url::ParseError| ApiError::OAuthConfiguration(error.to_string()));
        }
        let mut url = configuration.authorization_url.clone();
        match url.path().strip_suffix("/login/oauth/authorize") {
            Some(prefix) => {
                let path = format!("{prefix}/login/device/code");
                url.set_path(&path);
                url.set_query(None);
                Ok(url)
            }
            None => Err(ApiError::OAuthConfiguration(format!(
                "the device flow is not configured for {}: set {name}",
                provider.as_str()
            ))),
        }
    }
}
