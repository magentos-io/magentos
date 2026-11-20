//! `magentos login`, `magentos logout`, and `magentos auth status`: signing
//! in at the identity service and keeping the credential (see
//! [`crate::credentials`]).

use std::{io::BufRead, path::Path, sync::Arc, time::Duration};

use clap::{Args, Subcommand};
use magentos_client::{
    oauth::{Loopback, open_browser},
    session::{self, DevicePoll, Pkce, Session},
};
use magentos_contracts::{IdentityProviderSummary, TokenResponse};
use url::Url;

use crate::{
    ApiVersion,
    client::ApiClient,
    credentials::{self, Keeper, Store, StoreKind},
    error::CliError,
};

/// How long the browser sign-in may take.
const BROWSER_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Arguments of `magentos login`.
#[derive(Args)]
pub(crate) struct LoginArgs {
    /// Identity provider to sign in through, by slug; needed when the
    /// deployment has several.
    #[arg(long)]
    provider: Option<String>,
    /// Sign in on another device's browser with a code, for terminals
    /// without one, such as over SSH.
    #[arg(long, conflicts_with_all = ["with_token", "provider"])]
    device: bool,
    /// Read a token from standard input instead of signing in: an agent
    /// token (`mag_...`), or the operator token before sign-in is configured.
    #[arg(long)]
    with_token: bool,
    /// Where to keep the credential: the system keychain (the default on
    /// macOS and Windows), `~/.magentos` (elsewhere), or this working copy's
    /// `.magentos`, kept out of Git.
    #[arg(long, value_enum)]
    store: Option<StoreKind>,
}

/// Arguments of `magentos logout`.
#[derive(Args)]
pub(crate) struct LogoutArgs {
    /// Forget the credential of this store only; by default, the one in use.
    #[arg(long, value_enum)]
    store: Option<StoreKind>,
}

/// `magentos auth`.
#[derive(Subcommand)]
pub(crate) enum AuthCommand {
    /// Show which credential is in use and whom it signs in.
    Status,
}

/// The connection settings these commands need.
pub(crate) struct Connection<'a> {
    pub(crate) api_url: &'a Url,
    pub(crate) api_version: ApiVersion,
    pub(crate) token: Option<String>,
    pub(crate) dir: &'a Path,
}

/// `magentos login`.
pub(crate) async fn login(args: LoginArgs, connection: Connection<'_>) -> Result<(), CliError> {
    let api_url = connection.api_url;
    let kind = args.store.unwrap_or_else(StoreKind::default_for_platform);
    let store = Store::of_kind(kind, connection.dir)?;
    let http = credentials::http_client()?;

    if args.with_token {
        let mut token = String::new();
        std::io::stdin().lock().read_line(&mut token)?;
        let token = token.trim().to_owned();
        if token.is_empty() {
            return Err(CliError::Context(
                "no token on standard input; pipe one in, such as: magentos login --with-token < token.txt"
                    .to_owned(),
            ));
        }
        // Only a token the API accepts is kept.
        let client = ApiClient::new(
            api_url.clone(),
            connection.api_version,
            Some(token.clone()),
            None,
        )?;
        let me = client.api().me().await?;
        store.save(api_url, &token)?;
        eprintln!("Kept the token in {}.", store.describe());
        println!("{}", serde_json::to_string_pretty(&me.principal)?);
        return Ok(());
    }

    let tokens = if args.device {
        sign_in_on_device(&http, api_url).await?
    } else {
        sign_in_in_browser(&http, api_url, args.provider.as_deref()).await?
    };
    let session = Arc::new(Session::signed_in(
        http,
        api_url,
        tokens,
        Arc::new(Keeper {
            store: store.clone(),
            api_url: api_url.clone(),
        }),
    )?);
    let access = session.access_token().await?;
    let client = ApiClient::new(
        api_url.clone(),
        connection.api_version,
        Some(access),
        Some(session),
    )?;
    let me = client.api().me().await?;
    eprintln!("Signed in. The session is kept in {}.", store.describe());
    println!("{}", serde_json::to_string_pretty(&me.principal)?);
    Ok(())
}

/// The provider to sign in through: the one named, or the only one.
fn choose_provider(
    providers: Vec<IdentityProviderSummary>,
    named: Option<&str>,
) -> Result<IdentityProviderSummary, CliError> {
    let slugs = || {
        providers
            .iter()
            .map(|provider| provider.slug.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match named {
        Some(slug) => providers
            .iter()
            .find(|provider| provider.slug == slug)
            .cloned()
            .ok_or_else(|| {
                CliError::Context(format!(
                    "no identity provider {slug:?}; choose one of: {}",
                    slugs()
                ))
            }),
        None => match providers.as_slice() {
            [] => Err(CliError::Context(
                "this deployment has no identity provider; use `magentos login --with-token`"
                    .to_owned(),
            )),
            [only] => Ok(only.clone()),
            _ => Err(CliError::Context(format!(
                "choose an identity provider with --provider: {}",
                slugs()
            ))),
        },
    }
}

async fn sign_in_in_browser(
    http: &reqwest::Client,
    api_url: &Url,
    provider: Option<&str>,
) -> Result<TokenResponse, CliError> {
    let providers = session::list_providers(http, api_url).await?.providers;
    let provider = choose_provider(providers, provider)?;
    let loopback = Loopback::bind(0).await?;
    let redirect_uri = format!("http://127.0.0.1:{}/callback", loopback.port());
    let pkce = Pkce::new();
    let state = session::random_state();
    let url = session::login_url(api_url, &provider.slug, &redirect_uri, &pkce, &state);
    eprintln!(
        "Signing in through {}. If no browser opens, visit:\n{url}",
        provider.name
    );
    if let Err(error) = open_browser(url.as_str()) {
        eprintln!("(the browser could not be opened: {error})");
    }
    let callback = loopback
        .wait(BROWSER_TIMEOUT)
        .await
        .map_err(|error| CliError::OAuth(error.to_string()))?;
    if callback.state != state {
        return Err(CliError::OAuth(
            "the sign-in came back for another request; start again".to_owned(),
        ));
    }
    Ok(session::redeem_code(http, api_url, &callback.code, &pkce, &redirect_uri).await?)
}

async fn sign_in_on_device(
    http: &reqwest::Client,
    api_url: &Url,
) -> Result<TokenResponse, CliError> {
    let codes = session::start_device(http, api_url).await?;
    eprintln!(
        "To sign in, open {} on any device and enter the code:\n\n    {}\n\nor open {}",
        codes.verification_uri, codes.user_code, codes.verification_uri_complete
    );
    let mut interval = Duration::from_secs(codes.interval);
    loop {
        tokio::time::sleep(interval).await;
        match session::poll_device(http, api_url, &codes.device_code).await? {
            DevicePoll::Pending => {}
            DevicePoll::SlowDown => interval += Duration::from_secs(5),
            DevicePoll::SignedIn(tokens) => return Ok(tokens),
        }
    }
}

/// `magentos logout`.
pub(crate) async fn logout(args: LogoutArgs, connection: Connection<'_>) -> Result<(), CliError> {
    let api_url = connection.api_url;
    let found = match args.store {
        Some(kind) => {
            let store = Store::of_kind(kind, connection.dir)?;
            store
                .load(api_url)?
                .map(|credential| credentials::Found { store, credential })
        }
        None => credentials::find(api_url, connection.dir)?,
    };
    let Some(found) = found else {
        eprintln!("Not signed in to {api_url}.");
        return Ok(());
    };
    if credentials::is_session_token(&found.credential) {
        let session = Session::new(
            credentials::http_client()?,
            api_url,
            found.credential,
            Arc::new(session::Ephemeral),
        );
        // The credential is forgotten even when the service cannot be told.
        if let Err(error) = session.logout().await {
            eprintln!("(the identity service could not end the session: {error})");
        }
    }
    found.store.remove(api_url)?;
    eprintln!(
        "Signed out of {api_url}; forgot the credential in {}.",
        found.store.describe()
    );
    Ok(())
}

/// `magentos auth status`.
pub(crate) async fn status(connection: Connection<'_>) -> Result<(), CliError> {
    let api_url = connection.api_url;
    let source = match &connection.token {
        Some(_) => "--token or MAGENTOS_TOKEN".to_owned(),
        None => match credentials::find(api_url, connection.dir)? {
            Some(found) => {
                let kind = if credentials::is_session_token(&found.credential) {
                    "session"
                } else {
                    "token"
                };
                format!("the {kind} in {}", found.store.describe())
            }
            None => {
                eprintln!("Not signed in to {api_url}; run `magentos login`.");
                return Ok(());
            }
        },
    };
    let resolved = credentials::resolve(api_url, connection.token, connection.dir).await?;
    let client = ApiClient::new(
        api_url.clone(),
        connection.api_version,
        resolved.token,
        resolved.session,
    )?;
    let me = client.api().me().await?;
    eprintln!("Signed in to {api_url} with {source}.");
    println!("{}", serde_json::to_string_pretty(&me)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use magentos_contracts::IdentityProviderSummary;
    use uuid::Uuid;

    use super::choose_provider;

    fn provider(slug: &str) -> IdentityProviderSummary {
        IdentityProviderSummary {
            id: Uuid::new_v4(),
            slug: slug.to_owned(),
            name: slug.to_uppercase(),
        }
    }

    #[test]
    fn the_only_provider_is_chosen_and_several_need_a_name() {
        assert_eq!(
            choose_provider(vec![provider("dex")], None).unwrap().slug,
            "dex"
        );
        let both = || vec![provider("dex"), provider("okta")];
        let error = choose_provider(both(), None).unwrap_err().to_string();
        assert!(error.contains("--provider: dex, okta"), "{error}");
        assert_eq!(choose_provider(both(), Some("okta")).unwrap().slug, "okta");
        assert!(choose_provider(both(), Some("google")).is_err());
        assert!(
            choose_provider(Vec::new(), None)
                .unwrap_err()
                .to_string()
                .contains("--with-token")
        );
    }
}
