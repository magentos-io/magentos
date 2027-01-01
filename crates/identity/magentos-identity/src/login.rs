//! Signing in through an OIDC provider.
//!
//! 1. A client (the CLI on a loopback port, or the web console) sends the
//!    browser to `GET /identity/v1/login/{slug}` with its `redirect_uri`, a
//!    PKCE `code_challenge` (S256), and an optional `state`.
//! 2. The service records the attempt and sends the browser to the
//!    provider, with a state, nonce, and PKCE challenge of its own.
//! 3. The provider sends it back to `GET /identity/v1/oidc/callback`. The
//!    service redeems the provider's code, verifies the ID token, finds or
//!    creates the account, and sends the browser to the client's
//!    `redirect_uri` with a one-time code, valid for a minute.
//! 4. The client posts that code and its PKCE verifier to
//!    `POST /identity/v1/token` (`grant_type=authorization_code`) and gets an
//!    access token and a session token.
//!
//! A device without a browser signs in the same way, except that the
//! attempt answers its device authorization instead of a client (see
//! [`crate::device`]).
//!
//! An identity links to an account by the provider's subject, never by
//! email: the first sign-in claims an invitation whose email the provider
//! verified, and only that (provider, subject) signs in to it afterwards.

use axum::{
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use magentos_contracts::{
    ACCOUNT_PROVISIONED_EVENT, ACCOUNT_UPDATED_EVENT, AccountResponse, IdentityProviderSummary,
    ListIdentityProvidersResponse, normalize_email,
};
use openidconnect::{
    AuthenticationFlow, AuthorizationCode, CsrfToken, Nonce, PkceCodeChallenge, PkceCodeVerifier,
    Scope, TokenResponse as _, core::CoreResponseType,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use url::Url;
use uuid::Uuid;

use crate::{
    accounts::{self, ACCOUNT_COLUMNS, AccountRow},
    agents::{hash_key, random_base62},
    db, device, oauth,
    providers::{Provider, Provisioning},
    routes::AppState,
    sessions::{self, SessionHolder, SessionPolicy},
};

const START_OPERATION: &str = "sign_in.start";
const CALLBACK_OPERATION: &str = "sign_in.callback";
const COMPLETE_OPERATION: &str = "sign_in.complete";
const REDEEM_OPERATION: &str = "sign_in.redeem";
/// How long a person has to sign in at the provider.
const ATTEMPT_SECONDS: i64 = 10 * 60;
/// How long the client has to redeem its one-time code.
const CODE_SECONDS: i64 = 60;
/// Marker of the one-time codes handed to clients.
const CODE_MARKER: &str = "mic_";
const MAX_CLIENT_STATE_LENGTH: usize = 512;

/// Who may sign in, and where clients may be sent back to.
#[derive(Clone, Debug)]
pub struct SignInPolicy {
    /// `<issuer>/v1/oidc/callback`, registered at every provider.
    pub callback: String,
    /// Origins besides loopback that may receive one-time codes: the
    /// service's own public origin, where the console is served, and
    /// `MAGENTOS_CONSOLE_URL`.
    pub redirect_origins: Vec<url::Origin>,
    /// Emails whose holders administer the deployment.
    pub bootstrap_admins: Vec<String>,
    /// How long sessions last.
    pub sessions: SessionPolicy,
    /// The resources (MCP endpoints) a connected client may ask tokens for,
    /// as exact URLs; empty accepts any URL.
    pub oauth_resources: Vec<String>,
}

impl SignInPolicy {
    /// The policy `settings` describe.
    pub fn from_settings(settings: &crate::IdentitySettings) -> Self {
        let mut redirect_origins = vec![settings.issuer.origin()];
        redirect_origins.extend(settings.console_origins.iter().cloned());
        let duration = |duration: std::time::Duration| {
            chrono::Duration::from_std(duration).unwrap_or(chrono::Duration::MAX)
        };
        Self {
            callback: format!("{}/v1/oidc/callback", settings.issuer),
            redirect_origins,
            bootstrap_admins: settings.bootstrap_admins.clone(),
            sessions: SessionPolicy {
                idle_timeout: duration(settings.session_idle_timeout),
                max_lifetime: duration(settings.session_max_lifetime),
            },
            oauth_resources: settings.oauth_resources.clone(),
        }
    }

    /// Whether a one-time code may be sent to `uri`: an http URL on a
    /// loopback address, any port, or an https or http URL of an allowed
    /// origin. Nothing with a fragment or credentials.
    pub fn allows_redirect(&self, uri: &Url) -> bool {
        if uri.fragment().is_some() || !uri.username().is_empty() || uri.password().is_some() {
            return false;
        }
        let loopback = uri.scheme() == "http"
            && matches!(
                uri.host(),
                Some(url::Host::Domain("localhost"))
                    | Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
                    | Some(url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST))
            );
        loopback || self.redirect_origins.contains(&uri.origin())
    }
}

/// What a provider vouched for, once its ID token is verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedIdentity {
    /// The provider's stable id of the person.
    pub subject: String,
    /// Their email, as the provider gave it.
    pub email: Option<String>,
    /// Whether the provider verified that email.
    pub email_verified: bool,
    /// Their name, if the provider gave one.
    pub name: Option<String>,
}

/// Why a sign-in was refused, shown to the person on the client.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignInRefusal {
    /// No account, and the provider does not create them.
    #[error("no invitation for this email; ask an administrator to invite you")]
    NotInvited,
    /// The provider gave no email it verified.
    #[error("the identity provider did not give a verified email")]
    NoVerifiedEmail,
    /// The email belongs to an account that signs in another way.
    #[error("this email's account signs in through another identity")]
    EmailLinkedElsewhere,
    /// The account is disabled or deleted.
    #[error("this account is disabled")]
    Disabled,
    /// The sign-in took too long, or was completed already.
    #[error("this sign-in expired; start again")]
    Expired,
}

/// `GET /identity/v1/providers`: where people may sign in. Public.
pub(crate) async fn list_providers(State(state): State<AppState>) -> impl IntoResponse {
    axum::Json(ListIdentityProvidersResponse {
        providers: state
            .providers
            .list()
            .iter()
            .map(|provider| IdentityProviderSummary {
                id: provider.id,
                slug: provider.slug.clone(),
                name: provider.name.clone(),
            })
            .collect(),
    })
}

#[derive(Deserialize)]
pub(crate) struct StartQuery {
    redirect_uri: String,
    code_challenge: String,
    code_challenge_method: Option<String>,
    state: Option<String>,
}

/// A refusal to start, before any redirect is trusted: plain text.
fn bad_request(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        [(header::CACHE_CONTROL, "no-store")],
        message.to_owned(),
    )
        .into_response()
}

/// `GET /identity/v1/login/{slug}`: sends the browser to the provider.
pub(crate) async fn start(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<StartQuery>,
) -> Response {
    let Some(provider) = state.providers.by_slug(&slug) else {
        return (StatusCode::NOT_FOUND, "no such identity provider").into_response();
    };
    let Some(redirect) = Url::parse(&query.redirect_uri)
        .ok()
        .filter(|uri| state.sign_in.allows_redirect(uri))
    else {
        return bad_request("redirect_uri is not an address this service sends codes to");
    };
    if query
        .code_challenge_method
        .as_deref()
        .is_some_and(|method| method != "S256")
    {
        return bad_request("code_challenge_method must be S256");
    }
    let challenge_valid = (43..=128).contains(&query.code_challenge.len())
        && query
            .code_challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte));
    if !challenge_valid {
        return bad_request("code_challenge must be a base64url S256 challenge");
    }
    if query
        .state
        .as_ref()
        .is_some_and(|state| state.len() > MAX_CLIENT_STATE_LENGTH)
    {
        return bad_request("state is too long");
    }
    let target = Target::Client {
        redirect_uri: redirect.as_str(),
        state: query.state.as_deref(),
        code_challenge: &query.code_challenge,
    };
    send_to_provider(&state, provider, target).await
}

/// Whom a sign-in at a provider answers.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Target<'a> {
    /// A client, sent a one-time code at its redirect.
    Client {
        redirect_uri: &'a str,
        state: Option<&'a str>,
        code_challenge: &'a str,
    },
    /// A device authorization, approved for the device to poll.
    Device(Uuid),
    /// An authorization request of a connected client (see [`crate::oauth`]):
    /// once the account is resolved, the person chooses an agent and
    /// approves, in the same browser.
    OAuth(Uuid),
}

/// Records a sign-in for `target` and sends the browser to `provider`.
pub(crate) async fn send_to_provider(
    state: &AppState,
    provider: &Provider,
    target: Target<'_>,
) -> Response {
    let client = match state
        .providers
        .client(provider, &state.sign_in.callback)
        .await
    {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, provider = %provider.slug, "the identity provider cannot be reached");
            return (
                StatusCode::BAD_GATEWAY,
                "the identity provider cannot be reached; try again",
            )
                .into_response();
        }
    };
    let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
    let mut request = client.client.authorize_url(
        AuthenticationFlow::<CoreResponseType>::AuthorizationCode,
        CsrfToken::new_random,
        Nonce::new_random,
    );
    for scope in &provider.config.scopes {
        request = request.add_scope(Scope::new(scope.clone()));
    }
    let (url, csrf, nonce) = request.set_pkce_challenge(pkce_challenge).url();

    let recorded = record_attempt(
        &state.pool,
        provider.id,
        &hash_key(csrf.secret()),
        nonce.secret(),
        pkce_verifier.secret(),
        target,
    )
    .await;
    if let Err(error) = recorded {
        tracing::error!(%error, "recording a sign-in failed");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "the sign-in could not start",
        )
            .into_response();
    }
    Redirect::to(url.as_str()).into_response()
}

async fn record_attempt(
    pool: &PgPool,
    provider_id: Uuid,
    state_hash: &str,
    nonce: &str,
    pkce_verifier: &str,
    target: Target<'_>,
) -> Result<(), sqlx::Error> {
    let (redirect_uri, client_state, code_challenge, device, authorization) = match target {
        Target::Client {
            redirect_uri,
            state,
            code_challenge,
        } => (Some(redirect_uri), state, Some(code_challenge), None, None),
        Target::Device(id) => (None, None, None, Some(id), None),
        Target::OAuth(id) => (None, None, None, None, Some(id)),
    };
    let mut transaction = db::begin_change(pool, START_OPERATION, None).await?;
    // Attempts nobody finished are of no use past their expiry.
    sqlx::query("DELETE FROM login_attempts WHERE expires_at < now() - interval '1 day'")
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO login_attempts
            (id, state_hash, provider_id, nonce, pkce_verifier, client_redirect_uri,
             client_state, client_code_challenge, device_authorization_id, expires_at,
             oauth_authorization_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now() + make_interval(secs => $10), $11)",
    )
    .bind(Uuid::new_v4())
    .bind(state_hash)
    .bind(provider_id)
    .bind(nonce)
    .bind(pkce_verifier)
    .bind(redirect_uri)
    .bind(client_state)
    .bind(code_challenge)
    .bind(device)
    .bind(ATTEMPT_SECONDS as f64)
    .bind(authorization)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

/// Takes the attempt `csrf` names, so its state answers only one callback,
/// whatever that callback's outcome.
async fn claim_attempt(pool: &PgPool, csrf: &str) -> Result<Option<Attempt>, sqlx::Error> {
    let mut transaction = db::begin_change(pool, CALLBACK_OPERATION, None).await?;
    let attempt = sqlx::query_as::<_, Attempt>(
        "UPDATE login_attempts SET completed_at = now()
         WHERE state_hash = $1 AND completed_at IS NULL AND expires_at > now()
         RETURNING id, provider_id, nonce, pkce_verifier, client_redirect_uri, client_state,
                   device_authorization_id, oauth_authorization_id",
    )
    .bind(hash_key(csrf))
    .fetch_optional(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(attempt)
}

#[derive(Deserialize)]
pub(crate) struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// A sign-in in flight, as the callback reads it.
#[derive(FromRow)]
struct Attempt {
    id: Uuid,
    provider_id: Uuid,
    nonce: String,
    pkce_verifier: String,
    client_redirect_uri: Option<String>,
    client_state: Option<String>,
    device_authorization_id: Option<Uuid>,
    oauth_authorization_id: Option<Uuid>,
}

/// Sends the browser back to the client with `pairs` and its state.
fn back_to_client(attempt: &Attempt, pairs: &[(&str, &str)]) -> Response {
    let Some(Ok(mut url)) = attempt.client_redirect_uri.as_deref().map(Url::parse) else {
        return bad_request("the sign-in's redirect is not valid");
    };
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
        if let Some(state) = &attempt.client_state {
            query.append_pair("state", state);
        }
    }
    Redirect::to(url.as_str()).into_response()
}

/// Tells whoever the attempt answers that the sign-in was refused.
async fn refused(state: &AppState, attempt: &Attempt, description: &str) -> Response {
    if let Some(authorization) = attempt.oauth_authorization_id {
        return oauth::refused(state, authorization, description).await;
    }
    match attempt.device_authorization_id {
        Some(device) => device::refused(&state.pool, device, description).await,
        None => back_to_client(
            attempt,
            &[
                ("error", "access_denied"),
                ("error_description", description),
            ],
        ),
    }
}

/// `GET /identity/v1/oidc/callback`: where the provider sends the browser.
pub(crate) async fn callback(
    State(state): State<AppState>,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let Some(csrf) = query.state.as_deref() else {
        return bad_request("the identity provider sent no state");
    };
    let attempt = match claim_attempt(&state.pool, csrf).await {
        Ok(Some(attempt)) => attempt,
        Ok(None) => return bad_request("this sign-in expired or was completed; start again"),
        Err(error) => {
            tracing::error!(%error, "reading a sign-in failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "the sign-in failed").into_response();
        }
    };
    if let Some(error) = query.error.as_deref() {
        tracing::info!(%error, "the identity provider refused the sign-in");
        return refused(
            &state,
            &attempt,
            "the identity provider refused the sign-in",
        )
        .await;
    }
    let Some(code) = query.code else {
        return refused(&state, &attempt, "the identity provider sent no code").await;
    };
    let Some(provider) = state.providers.by_id(attempt.provider_id) else {
        return refused(
            &state,
            &attempt,
            "this identity provider is no longer enabled",
        )
        .await;
    };

    let identity = match verify(&state, provider, &attempt, code).await {
        Ok(identity) => identity,
        Err(error) => {
            tracing::warn!(%error, provider = %provider.slug, "a sign-in failed at the identity provider");
            return refused(
                &state,
                &attempt,
                "the identity provider's answer could not be verified",
            )
            .await;
        }
    };
    match complete(&state.pool, &state.sign_in, provider, attempt.id, &identity).await {
        Ok(Ok(Completion::Code(code))) => back_to_client(&attempt, &[("code", &code)]),
        Ok(Ok(Completion::Device)) => device::approved(),
        Ok(Ok(Completion::OAuth {
            authorization,
            browser_secret,
        })) => oauth::to_consent(&state, authorization, &browser_secret),
        Ok(Err(refusal)) => {
            tracing::info!(%refusal, provider = %provider.slug, "a sign-in was refused");
            refused(&state, &attempt, &refusal.to_string()).await
        }
        Err(error) => {
            tracing::error!(%error, "completing a sign-in failed");
            refused(&state, &attempt, "the sign-in failed; try again").await
        }
    }
}

/// Redeems the provider's code and verifies its ID token: issuer, audience,
/// expiry, signature against its published keys, and the nonce.
async fn verify(
    state: &AppState,
    provider: &Provider,
    attempt: &Attempt,
    code: String,
) -> Result<VerifiedIdentity, String> {
    let client = state
        .providers
        .client(provider, &state.sign_in.callback)
        .await?;
    let tokens = client
        .client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(|error| error.to_string())?
        .set_pkce_verifier(PkceCodeVerifier::new(attempt.pkce_verifier.clone()))
        .request_async(&client.http)
        .await
        .map_err(|error| format!("redeeming the code: {error}"))?;
    let id_token = tokens.id_token().ok_or("the provider sent no ID token")?;
    let claims = id_token
        .claims(
            &client.client.id_token_verifier(),
            &Nonce::new(attempt.nonce.clone()),
        )
        .map_err(|error| format!("verifying the ID token: {error}"))?;
    Ok(VerifiedIdentity {
        subject: claims.subject().as_str().to_owned(),
        email: claims.email().map(|email| email.as_str().to_owned()),
        email_verified: claims.email_verified().unwrap_or(false),
        name: claims
            .name()
            .and_then(|name| name.get(None))
            .map(|name| name.as_str().to_owned()),
    })
}

/// How a completed sign-in answers.
#[derive(Debug, PartialEq, Eq)]
pub enum Completion {
    /// The client's one-time code.
    Code(String),
    /// The device authorization is approved; the device gets its tokens on
    /// its next poll.
    Device,
    /// The account of a connected client's authorization is resolved; the
    /// browser goes on to consent, holding `browser_secret`.
    OAuth {
        /// The authorization request.
        authorization: Uuid,
        /// The secret the person's browser must present to decide.
        browser_secret: String,
    },
}

/// Finds or creates the account of `identity`, and finishes the attempt:
/// with a one-time code for its client, or by approving its device. All in
/// one transaction.
pub async fn complete(
    pool: &PgPool,
    policy: &SignInPolicy,
    provider: &Provider,
    attempt_id: Uuid,
    identity: &VerifiedIdentity,
) -> Result<Result<Completion, SignInRefusal>, sqlx::Error> {
    let mut transaction = db::begin_change(pool, COMPLETE_OPERATION, None).await?;
    // The callback took the attempt; it gets a code once, before it expires.
    let open: Option<(Uuid, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, device_authorization_id, oauth_authorization_id FROM login_attempts
         WHERE id = $1 AND completed_at IS NOT NULL AND code_hash IS NULL
           AND expires_at > now()
         FOR UPDATE",
    )
    .bind(attempt_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((_, device, authorization)) = open else {
        return Ok(Err(SignInRefusal::Expired));
    };
    let user_id = match link(&mut transaction, policy, provider, identity).await? {
        Ok(user_id) => user_id,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if let Some(authorization) = authorization {
        let browser_secret = random_base62(43);
        if !oauth::resolve(
            &mut transaction,
            authorization,
            user_id,
            provider.id,
            &browser_secret,
        )
        .await?
        {
            return Ok(Err(SignInRefusal::Expired));
        }
        transaction.commit().await?;
        return Ok(Ok(Completion::OAuth {
            authorization,
            browser_secret,
        }));
    }
    if let Some(device) = device {
        if !device::approve(&mut transaction, device, user_id, provider.id).await? {
            return Ok(Err(SignInRefusal::Expired));
        }
        transaction.commit().await?;
        return Ok(Ok(Completion::Device));
    }
    let code = format!("{CODE_MARKER}{}", random_base62(43));
    sqlx::query(
        "UPDATE login_attempts
         SET user_id = $2, code_hash = $3,
             code_expires_at = now() + make_interval(secs => $4)
         WHERE id = $1",
    )
    .bind(attempt_id)
    .bind(user_id)
    .bind(hash_key(&code))
    .bind(CODE_SECONDS as f64)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(Ok(Completion::Code(code)))
}

/// The account `identity` signs in to, linking or creating it on the first
/// sign-in, and keeping its email and role current.
async fn link(
    transaction: &mut Transaction<'static, Postgres>,
    policy: &SignInPolicy,
    provider: &Provider,
    identity: &VerifiedIdentity,
) -> Result<Result<Uuid, SignInRefusal>, sqlx::Error> {
    let verified_email = identity
        .email
        .as_deref()
        .filter(|_| identity.email_verified || provider.config.trust_email)
        .and_then(|email| normalize_email(email).ok());

    let linked: Option<Uuid> = sqlx::query_scalar(
        "UPDATE linked_identities SET last_signed_in_at = now(), email = COALESCE($3, email)
         WHERE provider_id = $1 AND subject = $2 RETURNING user_id",
    )
    .bind(provider.id)
    .bind(&identity.subject)
    .bind(&verified_email)
    .fetch_optional(&mut **transaction)
    .await?;

    let account = match linked {
        Some(user_id) => lock_account(transaction, "user_id = $1", &user_id).await?,
        None => {
            let Some(email) = verified_email.clone() else {
                return Ok(Err(SignInRefusal::NoVerifiedEmail));
            };
            let account = match lock_account(transaction, "email = $1", &email).await? {
                Some(account) if account.status == "invited" && account.deleted_at.is_none() => {
                    account
                }
                Some(_) => return Ok(Err(SignInRefusal::EmailLinkedElsewhere)),
                // A bootstrap admin needs no invitation: in an instance that
                // has just turned sign-in on, nobody could send one.
                None if provider.config.provisioning == Provisioning::Jit
                    || policy.bootstrap_admins.contains(&email) =>
                {
                    provision(transaction, &email, identity.name.as_deref()).await?
                }
                None => return Ok(Err(SignInRefusal::NotInvited)),
            };
            sqlx::query(
                "INSERT INTO linked_identities (provider_id, subject, user_id, email)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(provider.id)
            .bind(&identity.subject)
            .bind(account.user_id)
            .bind(&email)
            .execute(&mut **transaction)
            .await?;
            Some(account)
        }
    };
    let Some(account) = account else {
        return Ok(Err(SignInRefusal::Disabled));
    };
    if account.status == "disabled" || account.deleted_at.is_some() {
        return Ok(Err(SignInRefusal::Disabled));
    }

    let admin = account
        .email
        .as_deref()
        .is_some_and(|email| policy.bootstrap_admins.iter().any(|admin| admin == email));
    let row = sqlx::query_as::<_, AccountRow>(&format!(
        "UPDATE accounts
         SET status = 'active', activated_at = COALESCE(activated_at, now()),
             instance_role = CASE WHEN $2 THEN 'admin' ELSE instance_role END
         WHERE user_id = $1 AND (status <> 'active' OR ($2 AND instance_role <> 'admin'))
         RETURNING {ACCOUNT_COLUMNS}"
    ))
    .bind(account.user_id)
    .bind(admin)
    .fetch_optional(&mut **transaction)
    .await?;
    if let Some(row) = row {
        let changed = AccountResponse::try_from(row)?;
        accounts::enqueue(transaction, ACCOUNT_UPDATED_EVENT, &changed).await?;
    }
    Ok(Ok(account.user_id))
}

/// Creates the account of a first sign-in through a provider that creates
/// them: active at once, named as the provider names the person.
async fn provision(
    transaction: &mut Transaction<'static, Postgres>,
    email: &str,
    name: Option<&str>,
) -> Result<LockedAccount, sqlx::Error> {
    let display_name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(email);
    let row = sqlx::query_as::<_, AccountRow>(&format!(
        "INSERT INTO accounts (user_id, email, display_name, status, activated_at)
         VALUES ($1, $2, $3, 'active', now()) RETURNING {ACCOUNT_COLUMNS}"
    ))
    .bind(Uuid::new_v4())
    .bind(email)
    .bind(display_name)
    .fetch_one(&mut **transaction)
    .await?;
    let account = AccountResponse::try_from(row)?;
    accounts::enqueue(transaction, ACCOUNT_PROVISIONED_EVENT, &account).await?;
    Ok(LockedAccount {
        user_id: account.id.0,
        email: account.email,
        status: "active".to_owned(),
        deleted_at: None,
    })
}

#[derive(FromRow)]
struct LockedAccount {
    user_id: Uuid,
    email: Option<String>,
    status: String,
    deleted_at: Option<chrono::DateTime<Utc>>,
}

async fn lock_account<T>(
    transaction: &mut Transaction<'static, Postgres>,
    condition: &str,
    value: &T,
) -> Result<Option<LockedAccount>, sqlx::Error>
where
    T: for<'q> sqlx::Encode<'q, Postgres> + sqlx::Type<Postgres> + Sync,
{
    sqlx::query_as::<_, LockedAccount>(&format!(
        "SELECT user_id, email, status, deleted_at FROM accounts WHERE {condition} FOR UPDATE"
    ))
    .bind(value)
    .fetch_optional(&mut **transaction)
    .await
}

/// Why a one-time code was refused; the client is told only `invalid_grant`.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RedeemError {
    /// Unknown, used, expired, or for another redirect.
    #[error("the code is not valid")]
    Invalid,
    /// The PKCE verifier does not match the challenge.
    #[error("the code verifier does not match")]
    Verifier,
    /// The account was disabled meanwhile.
    #[error("the account is disabled")]
    Disabled,
}

#[derive(FromRow)]
struct Redeemable {
    id: Uuid,
    provider_id: Uuid,
    user_id: Uuid,
    client_redirect_uri: String,
    client_code_challenge: String,
}

/// Spends a one-time code for a new session. Returns the session token and
/// who it signs in.
pub async fn redeem(
    pool: &PgPool,
    sessions_policy: SessionPolicy,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
    user_agent: Option<&str>,
) -> Result<Result<(String, SessionHolder), RedeemError>, sqlx::Error> {
    let mut transaction = db::begin_change(pool, REDEEM_OPERATION, None).await?;
    let Some(attempt) = sqlx::query_as::<_, Redeemable>(
        "SELECT id, provider_id, user_id, client_redirect_uri, client_code_challenge
         FROM login_attempts
         WHERE code_hash = $1 AND code_used_at IS NULL AND code_expires_at > now()
           AND user_id IS NOT NULL
         FOR UPDATE",
    )
    .bind(hash_key(code))
    .fetch_optional(&mut *transaction)
    .await?
    else {
        return Ok(Err(RedeemError::Invalid));
    };
    // The code is spent whatever happens next: a wrong verifier does not get
    // another try.
    sqlx::query("UPDATE login_attempts SET code_used_at = now() WHERE id = $1")
        .bind(attempt.id)
        .execute(&mut *transaction)
        .await?;
    let outcome = if attempt.client_redirect_uri != redirect_uri {
        Err(RedeemError::Invalid)
    } else if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
        != attempt.client_code_challenge
    {
        Err(RedeemError::Verifier)
    } else {
        let role: Option<String> = sqlx::query_scalar(
            "SELECT instance_role FROM accounts
             WHERE user_id = $1 AND status = 'active' AND deleted_at IS NULL",
        )
        .bind(attempt.user_id)
        .fetch_optional(&mut *transaction)
        .await?;
        match role {
            None => Err(RedeemError::Disabled),
            Some(role) => {
                let (token, session_id) = sessions::create(
                    &mut transaction,
                    sessions_policy,
                    attempt.user_id,
                    attempt.provider_id,
                    user_agent,
                )
                .await?;
                Ok((
                    token,
                    SessionHolder {
                        session_id,
                        user_id: attempt.user_id,
                        provider_id: attempt.provider_id,
                        instance_role: sessions::role(&role),
                        delegation: None,
                    },
                ))
            }
        }
    };
    transaction.commit().await?;
    Ok(outcome)
}
