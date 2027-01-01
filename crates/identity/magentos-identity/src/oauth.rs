//! Connected clients: programs such as MCP clients that sign a person in
//! through the browser and then act as one of their agents (OAuth 2.1, with
//! PKCE and dynamic client registration; see ADR 0024 and
//! `docs/design/mcp-oauth.md`).
//!
//! 1. A client registers itself at `POST /identity/v1/oauth/register`
//!    (RFC 7591) and gets a `client_id`. It is public: there is no secret.
//! 2. It sends the browser to `GET /identity/v1/oauth/authorize`. The service
//!    records the request and starts the usual provider sign-in with
//!    [`Target::OAuth`], so an account is found, invited, or created by the
//!    same rules as any other sign-in (see [`crate::login`]).
//! 3. The provider callback resolves the account, puts a secret in the
//!    person's browser, and sends it to `GET /identity/v1/oauth/consent`. A
//!    person who owns no agent is sent to the console to register one, and
//!    comes back; otherwise they choose an agent and approve or refuse.
//! 4. Approving sends the browser to the client's `redirect_uri` with a
//!    one-time code, valid for a minute. The client posts it with its PKCE
//!    verifier to `POST /identity/v1/token`, and gets the agent's access
//!    tokens, which name the person as `act`, and a session token.
//!
//! The session ends like any other, and also when the agent is disabled,
//! deleted, or no longer the person's.

use axum::{
    Form, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use url::Url;
use uuid::Uuid;

use crate::{
    agents::{hash_key, random_base62},
    db,
    device::{escape, page, page_posting_to},
    login::{self, RedeemError, Target},
    routes::AppState,
    sessions::{self, SessionHolder, SessionPolicy},
};

const REGISTER_OPERATION: &str = "oauth.register";
const AUTHORIZE_OPERATION: &str = "oauth.authorize";
const DECIDE_OPERATION: &str = "oauth.decide";
const REDEEM_OPERATION: &str = "oauth.redeem";

/// Marker of client ids.
const CLIENT_MARKER: &str = "mcl_";
/// Marker of the one-time codes handed to clients, as for every sign-in.
const CODE_MARKER: &str = "mic_";
/// How long the person has to sign in, onboard, and decide.
const AUTHORIZATION_SECONDS: i64 = 30 * 60;
/// How long the client has to redeem its code.
const CODE_SECONDS: i64 = 60;
/// A client nobody used for this long is forgotten.
pub(crate) const CLIENT_DAYS: i64 = 30;
/// Clients that may exist at once, and that may register in an hour: the
/// registration is open to anyone, so it is bounded.
const MAX_CLIENTS: i64 = 5_000;
const MAX_REGISTRATIONS_PER_HOUR: i64 = 120;
const MAX_REDIRECT_URIS: usize = 10;
const MAX_URI_LENGTH: usize = 2_048;
const MAX_STATE_LENGTH: usize = 512;
/// Agents the consent screen lists.
const MAX_AGENTS_LISTED: i64 = 50;
/// The scope the service advertises and puts in the tokens it issues.
const SCOPE: &str = magentos_auth_token::MCP_SCOPE;
/// Cookie that ties the consent screen to the browser that signed in.
const BROWSER_COOKIE: &str = "magentos_oauth";
/// Schemes a client may never be redirected to.
const FORBIDDEN_SCHEMES: &[&str] = &[
    "javascript",
    "data",
    "file",
    "vbscript",
    "blob",
    "about",
    "ftp",
    "ws",
    "wss",
];

/// `GET /identity/.well-known/oauth-authorization-server` (RFC 8414).
pub(crate) async fn metadata(State(state): State<AppState>) -> Response {
    let issuer = &state.issuer;
    (
        [(header::CACHE_CONTROL, "public, max-age=60")],
        Json(json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/v1/oauth/authorize"),
            "token_endpoint": format!("{issuer}/v1/token"),
            "registration_endpoint": format!("{issuer}/v1/oauth/register"),
            "jwks_uri": format!("{issuer}/.well-known/jwks.json"),
            "response_types_supported": ["code"],
            "response_modes_supported": ["query"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
            "scopes_supported": [SCOPE],
        })),
    )
        .into_response()
}

/// A client's registration request (RFC 7591), as far as a public client
/// needs it.
#[derive(Debug, Deserialize)]
pub(crate) struct RegisterRequest {
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
}

#[derive(Serialize)]
struct RegisterResponse {
    client_id: String,
    client_id_issued_at: i64,
    client_name: String,
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: &'static str,
    grant_types: [&'static str; 2],
    response_types: [&'static str; 1],
    scope: &'static str,
}

fn registration_error(status: StatusCode, error: &'static str, description: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

/// Whether a client may be sent codes at `uri`: an https address, a loopback
/// address over http (any port), or the private scheme of a native app.
pub(crate) fn valid_redirect(uri: &str) -> bool {
    if uri.len() > MAX_URI_LENGTH || !uri.bytes().all(|byte| byte.is_ascii_graphic()) {
        return false;
    }
    let Ok(url) = Url::parse(uri) else {
        return false;
    };
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => matches!(
            url.host_str(),
            Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
        ),
        scheme => !FORBIDDEN_SCHEMES.contains(&scheme),
    }
}

/// `POST /identity/v1/oauth/register`.
pub(crate) async fn register(
    State(state): State<AppState>,
    Json(request): Json<RegisterRequest>,
) -> Response {
    if request
        .token_endpoint_auth_method
        .as_deref()
        .is_some_and(|method| method != "none")
    {
        return registration_error(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "only public clients are supported: token_endpoint_auth_method must be none",
        );
    }
    let grants_ok = request.grant_types.as_ref().is_none_or(|grants| {
        grants
            .iter()
            .all(|grant| matches!(grant.as_str(), "authorization_code" | "refresh_token"))
    });
    let responses_ok = request
        .response_types
        .as_ref()
        .is_none_or(|types| types.iter().all(|kind| kind == "code"));
    if !grants_ok || !responses_ok {
        return registration_error(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "grant_types must be authorization_code and refresh_token, response_types code",
        );
    }
    if request.redirect_uris.is_empty()
        || request.redirect_uris.len() > MAX_REDIRECT_URIS
        || !request.redirect_uris.iter().all(|uri| valid_redirect(uri))
    {
        return registration_error(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "redirect_uris must be 1 to 10 https addresses, loopback http addresses, or app schemes, without fragments",
        );
    }
    let name = request
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("MCP client");
    if name.chars().count() > 100 || name.chars().any(char::is_control) {
        return registration_error(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "client_name must be at most 100 characters",
        );
    }

    let client_id = format!("{CLIENT_MARKER}{}", random_base62(32));
    let recorded = record_client(&state.pool, &client_id, name, &request.redirect_uris).await;
    match recorded {
        Ok(true) => (
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(RegisterResponse {
                client_id,
                client_id_issued_at: Utc::now().timestamp(),
                client_name: name.to_owned(),
                redirect_uris: request.redirect_uris,
                token_endpoint_auth_method: "none",
                grant_types: ["authorization_code", "refresh_token"],
                response_types: ["code"],
                scope: SCOPE,
            }),
        )
            .into_response(),
        Ok(false) => registration_error(
            StatusCode::TOO_MANY_REQUESTS,
            "temporarily_unavailable",
            "too many clients registered; try again later",
        ),
        Err(error) => {
            tracing::error!(%error, "registering a client failed");
            registration_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "the client could not be registered",
            )
        }
    }
}

/// Stores a client unless registrations are over their bounds. Returns
/// `false` when they are.
async fn record_client(
    pool: &PgPool,
    client_id: &str,
    name: &str,
    redirect_uris: &[String],
) -> Result<bool, sqlx::Error> {
    let mut transaction = db::begin_change(pool, REGISTER_OPERATION, None).await?;
    // Serializes registrations, so the bounds hold under concurrency.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('oauth_clients'))")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("DELETE FROM oauth_clients WHERE expires_at < now()")
        .execute(&mut *transaction)
        .await?;
    let (total, recent): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE created_at > now() - interval '1 hour')
         FROM oauth_clients",
    )
    .fetch_one(&mut *transaction)
    .await?;
    if total >= MAX_CLIENTS || recent >= MAX_REGISTRATIONS_PER_HOUR {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO oauth_clients (client_id, client_name, redirect_uris, expires_at)
         VALUES ($1, $2, $3, now() + make_interval(days => $4))",
    )
    .bind(client_id)
    .bind(name)
    .bind(redirect_uris)
    .bind(CLIENT_DAYS as i32)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(true)
}

#[derive(Deserialize)]
pub(crate) struct AuthorizeQuery {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    state: Option<String>,
    resource: Option<String>,
}

#[derive(FromRow)]
struct ClientRow {
    client_name: String,
    redirect_uris: Vec<String>,
}

/// Sends the browser back to the client with an error, as OAuth asks once
/// the client and its redirect are trusted.
fn error_redirect(
    redirect_uri: &str,
    client_state: Option<&str>,
    error: &str,
    description: &str,
) -> Response {
    let Ok(mut url) = Url::parse(redirect_uri) else {
        return page(
            StatusCode::BAD_REQUEST,
            "Sign in",
            "<p class=\"error\">The client's redirect is not valid.</p>",
        );
    };
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("error", error);
        query.append_pair("error_description", description);
        if let Some(state) = client_state {
            query.append_pair("state", state);
        }
    }
    Redirect::to(url.as_str()).into_response()
}

fn error_page(status: StatusCode, message: &str) -> Response {
    page(
        status,
        "Sign in",
        &format!("<p class=\"error\">{}</p>", escape(message)),
    )
}

fn valid_challenge(challenge: &str) -> bool {
    (43..=128).contains(&challenge.len())
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte))
}

/// `GET /identity/v1/oauth/authorize`: records the request and starts the
/// sign-in.
pub(crate) async fn authorize(
    State(state): State<AppState>,
    Query(query): Query<AuthorizeQuery>,
) -> Response {
    let (Some(client_id), Some(redirect_uri)) =
        (query.client_id.as_deref(), query.redirect_uri.as_deref())
    else {
        return error_page(
            StatusCode::BAD_REQUEST,
            "The client sent no client_id or redirect_uri.",
        );
    };
    let client = match sqlx::query_as::<_, ClientRow>(
        "SELECT client_name, redirect_uris FROM oauth_clients
         WHERE client_id = $1 AND expires_at > now()",
    )
    .bind(client_id)
    .fetch_optional(&state.pool)
    .await
    {
        Ok(client) => client,
        Err(error) => {
            tracing::error!(%error, "reading a client failed");
            return error_page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something failed. Try again.",
            );
        }
    };
    // Before the client and its redirect are known to match, nothing is
    // sent to the redirect: an error page is all there is.
    let Some(client) =
        client.filter(|client| client.redirect_uris.iter().any(|uri| uri == redirect_uri))
    else {
        return error_page(
            StatusCode::BAD_REQUEST,
            "This client is not registered, or its redirect address is not one it registered.",
        );
    };
    let client_state = query.state.as_deref();
    let refuse = |error: &str, description: &str| {
        error_redirect(redirect_uri, client_state, error, description)
    };
    if query.response_type.as_deref() != Some("code") {
        return refuse("unsupported_response_type", "response_type must be code");
    }
    if query
        .code_challenge_method
        .as_deref()
        .is_none_or(|method| method != "S256")
    {
        return refuse("invalid_request", "code_challenge_method must be S256");
    }
    let Some(challenge) = query
        .code_challenge
        .as_deref()
        .filter(|c| valid_challenge(c))
    else {
        return refuse(
            "invalid_request",
            "code_challenge must be a base64url S256 challenge",
        );
    };
    if client_state.is_some_and(|state| state.len() > MAX_STATE_LENGTH) {
        return refuse("invalid_request", "state is too long");
    }
    let resource = query.resource.as_deref();
    if resource
        .is_some_and(|resource| resource.len() > MAX_URI_LENGTH || Url::parse(resource).is_err())
    {
        return refuse("invalid_target", "resource must be an absolute URL");
    }
    // Tokens are for the MCP endpoints this deployment runs, when it says which.
    let known = &state.sign_in.oauth_resources;
    if !known.is_empty()
        && resource.is_some_and(|resource| {
            Url::parse(resource).is_ok_and(|url| !known.iter().any(|known| known == url.as_str()))
        })
    {
        return refuse(
            "invalid_target",
            "this resource is not one this service issues tokens for",
        );
    }
    let providers = state.providers.list();
    if providers.is_empty() {
        return refuse("temporarily_unavailable", "sign-in is not configured");
    }

    let authorization = Uuid::new_v4();
    let recorded = async {
        let mut transaction = db::begin_change(&state.pool, AUTHORIZE_OPERATION, None).await?;
        sqlx::query("DELETE FROM oauth_authorizations WHERE expires_at < now() - interval '1 day'")
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "UPDATE oauth_clients
             SET last_used_at = now(), expires_at = now() + make_interval(days => $2)
             WHERE client_id = $1",
        )
        .bind(client_id)
        .bind(CLIENT_DAYS as i32)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "INSERT INTO oauth_authorizations
                (id, client_id, redirect_uri, client_state, code_challenge, resource, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7))",
        )
        .bind(authorization)
        .bind(client_id)
        .bind(redirect_uri)
        .bind(client_state)
        .bind(challenge)
        .bind(resource)
        .bind(AUTHORIZATION_SECONDS as f64)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await
    }
    .await;
    if let Err(error) = recorded {
        tracing::error!(%error, "recording an authorization failed");
        return refuse("server_error", "the sign-in could not start");
    }

    if let [provider] = providers {
        return login::send_to_provider(&state, provider, Target::OAuth(authorization)).await;
    }
    let buttons: String = providers
        .iter()
        .map(|provider| {
            format!(
                "<form method=\"get\" action=\"login/{slug}\">\
                 <input type=\"hidden\" name=\"authorization\" value=\"{authorization}\">\
                 <button type=\"submit\">Continue with {name}</button></form>",
                slug = escape(&provider.slug),
                name = escape(&provider.name),
            )
        })
        .collect();
    page(
        StatusCode::OK,
        "Sign in to Magentos",
        &format!(
            "<p><strong>{}</strong> wants to connect to Magentos. Sign in to continue.</p>{buttons}",
            escape(&client.client_name)
        ),
    )
}

#[derive(Deserialize)]
pub(crate) struct LoginQuery {
    authorization: Uuid,
}

/// `GET /identity/v1/oauth/login/{slug}`: signs the person in at a provider,
/// for an authorization request that no one has signed in to yet.
pub(crate) async fn login(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<LoginQuery>,
) -> Response {
    let Some(provider) = state.providers.by_slug(&slug) else {
        return error_page(StatusCode::NOT_FOUND, "No such identity provider.");
    };
    let open: Result<Option<Uuid>, sqlx::Error> = sqlx::query_scalar(
        "SELECT id FROM oauth_authorizations
         WHERE id = $1 AND user_id IS NULL AND expires_at > now()",
    )
    .bind(query.authorization)
    .fetch_optional(&state.pool)
    .await;
    match open {
        Ok(Some(id)) => login::send_to_provider(&state, provider, Target::OAuth(id)).await,
        Ok(None) => error_page(
            StatusCode::NOT_FOUND,
            "This sign-in expired. Start again from the application.",
        ),
        Err(error) => {
            tracing::error!(%error, "reading an authorization failed");
            error_page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something failed. Try again.",
            )
        }
    }
}

/// Records, in the sign-in's transaction, whose account an authorization
/// request resolved to, and the hash of the secret the person's browser
/// will present to decide. `false` when the request expired or was decided.
pub(crate) async fn resolve(
    transaction: &mut Transaction<'static, Postgres>,
    authorization: Uuid,
    user_id: Uuid,
    provider_id: Uuid,
    browser_secret: &str,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE oauth_authorizations
         SET user_id = $2, provider_id = $3, browser_hash = $4
         WHERE id = $1 AND decided_at IS NULL AND expires_at > now()",
    )
    .bind(authorization)
    .bind(user_id)
    .bind(provider_id)
    .bind(hash_key(browser_secret))
    .execute(&mut **transaction)
    .await?
    .rows_affected();
    Ok(updated == 1)
}

/// The path the service's routes live under, such as `/identity`.
fn route_base(state: &AppState) -> String {
    Url::parse(&state.issuer)
        .map(|url| url.path().trim_end_matches('/').to_owned())
        .unwrap_or_default()
}

fn cookie(state: &AppState, value: &str, max_age: i64) -> HeaderValue {
    let secure = if state.issuer.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "{BROWSER_COOKIE}={value}; Path={}/v1/oauth; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}",
        route_base(state)
    ))
    .expect("a cookie of base62 and fixed text is a header value")
}

/// Sends the browser, which has just signed in, to the consent screen with
/// the secret that only it holds.
pub(crate) fn to_consent(state: &AppState, authorization: Uuid, browser_secret: &str) -> Response {
    let mut response = Redirect::to(&format!(
        "{}/v1/oauth/consent?authorization={authorization}",
        state.issuer
    ))
    .into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        cookie(state, browser_secret, AUTHORIZATION_SECONDS),
    );
    response
}

/// Tells the client that a sign-in of its authorization was refused.
pub(crate) async fn refused(state: &AppState, authorization: Uuid, description: &str) -> Response {
    let row: Result<Option<(String, Option<String>)>, sqlx::Error> = sqlx::query_as(
        "UPDATE oauth_authorizations SET denied_at = now(), decided_at = COALESCE(decided_at, now())
         WHERE id = $1 AND code_hash IS NULL
         RETURNING redirect_uri, client_state",
    )
    .bind(authorization)
    .fetch_optional(&state.pool)
    .await;
    match row {
        Ok(Some((redirect_uri, client_state))) => error_redirect(
            &redirect_uri,
            client_state.as_deref(),
            "access_denied",
            description,
        ),
        _ => error_page(
            StatusCode::BAD_REQUEST,
            "This sign-in expired or was decided.",
        ),
    }
}

/// An authorization request waiting for its person to decide.
#[derive(FromRow)]
struct Pending {
    id: Uuid,
    user_id: Uuid,
    redirect_uri: String,
    client_name: String,
    email: Option<String>,
}

#[derive(FromRow)]
struct OwnedAgent {
    agent_id: Uuid,
    name: Option<String>,
}

fn browser_secret(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            (name == BROWSER_COOKIE && !value.is_empty()).then(|| value.to_owned())
        })
}

/// The authorization `id` that this browser signed in to and nobody decided.
async fn pending(
    pool: &PgPool,
    headers: &HeaderMap,
    id: Uuid,
) -> Result<Option<Pending>, sqlx::Error> {
    let Some(secret) = browser_secret(headers) else {
        return Ok(None);
    };
    sqlx::query_as::<_, Pending>(
        "SELECT o.id, o.user_id, o.redirect_uri, c.client_name, a.email
         FROM oauth_authorizations o
              JOIN oauth_clients c ON c.client_id = o.client_id
              JOIN accounts a ON a.user_id = o.user_id
         WHERE o.id = $1 AND o.browser_hash = $2 AND o.decided_at IS NULL
           AND o.expires_at > now() AND a.status = 'active' AND a.deleted_at IS NULL",
    )
    .bind(id)
    .bind(hash_key(&secret))
    .fetch_optional(pool)
    .await
}

/// The agents `user_id` registered that a client may act as.
async fn owned_agents(pool: &PgPool, user_id: Uuid) -> Result<Vec<OwnedAgent>, sqlx::Error> {
    sqlx::query_as::<_, OwnedAgent>(
        "SELECT agent_id, name FROM known_agents
         WHERE owner_id = $1 AND disabled_at IS NULL AND deleted_at IS NULL
         ORDER BY name NULLS LAST, agent_id LIMIT $2",
    )
    .bind(user_id)
    .bind(MAX_AGENTS_LISTED)
    .fetch_all(pool)
    .await
}

/// The console's address, where a person registers an agent.
fn console_url(state: &AppState) -> String {
    let origin = state
        .sign_in
        .redirect_origins
        .get(1)
        .or_else(|| state.sign_in.redirect_origins.first());
    origin
        .map(|origin| origin.ascii_serialization())
        .unwrap_or_default()
}

/// What a form may be redirected to, as a CSP source: the client's origin,
/// or its scheme for an app.
fn redirect_source(redirect_uri: &str) -> String {
    match Url::parse(redirect_uri) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => {
            format!("'self' {}", url.origin().ascii_serialization())
        }
        Ok(url) => format!("'self' {}:", url.scheme()),
        Err(_) => "'self'".to_owned(),
    }
}

#[derive(Deserialize)]
pub(crate) struct ConsentQuery {
    authorization: Uuid,
}

/// `GET /identity/v1/oauth/consent`: onboarding, or the choice of an agent.
pub(crate) async fn consent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ConsentQuery>,
) -> Response {
    let pending = match pending(&state.pool, &headers, query.authorization).await {
        Ok(Some(pending)) => pending,
        Ok(None) => {
            return error_page(
                StatusCode::NOT_FOUND,
                "This sign-in expired, or it was started in another browser. Start again from the application.",
            );
        }
        Err(error) => {
            tracing::error!(%error, "reading an authorization failed");
            return error_page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something failed. Try again.",
            );
        }
    };
    let agents = match owned_agents(&state.pool, pending.user_id).await {
        Ok(agents) => agents,
        Err(error) => {
            tracing::error!(%error, "reading agents failed");
            return error_page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something failed. Try again.",
            );
        }
    };
    let client = escape(&pending.client_name);
    let account = pending
        .email
        .as_deref()
        .map(|email| format!("<p>Signed in as <strong>{}</strong>.</p>", escape(email)))
        .unwrap_or_default();
    let source = redirect_source(&pending.redirect_uri);
    if agents.is_empty() {
        let console = console_url(&state);
        let link = if console.is_empty() {
            "the console".to_owned()
        } else {
            format!("<a href=\"{0}\">the console</a>", escape(&console))
        };
        return page_posting_to(
            StatusCode::OK,
            "Register an agent first",
            &format!(
                "{account}<p><strong>{client}</strong> acts in Magentos as one of your agents, \
                 and you have none yet.</p>\
                 <p>Register an agent in {link}, then come back and check again. \
                 This sign-in stays open for 30 minutes.</p>\
                 <form method=\"get\" action=\"consent\">\
                 <input type=\"hidden\" name=\"authorization\" value=\"{id}\">\
                 <button type=\"submit\">Check again</button></form>\
                 <form method=\"post\" action=\"consent\">\
                 <input type=\"hidden\" name=\"authorization\" value=\"{id}\">\
                 <input type=\"hidden\" name=\"decision\" value=\"deny\">\
                 <button type=\"submit\">Cancel</button></form>",
                id = pending.id
            ),
            &source,
        );
    }
    let options: String = agents
        .iter()
        .enumerate()
        .map(|(index, agent)| {
            format!(
                "<label><input type=\"radio\" name=\"agent_id\" value=\"{id}\"{checked} required> {name}</label><br>",
                id = agent.agent_id,
                checked = if index == 0 { " checked" } else { "" },
                name = escape(agent.name.as_deref().unwrap_or("Unnamed agent")),
            )
        })
        .collect();
    let host = Url::parse(&pending.redirect_uri)
        .ok()
        .map(|url| url.host_str().unwrap_or(url.scheme()).to_owned())
        .unwrap_or_default();
    page_posting_to(
        StatusCode::OK,
        &format!("Connect {client}"),
        &format!(
            "{account}<p><strong>{client}</strong> (sending you back to <code>{host}</code>) \
             asks to act in Magentos as one of your agents. It can do what that agent may do, \
             until you disable the agent or it expires. Continue only if you started this \
             yourself.</p>\
             <form method=\"post\" action=\"consent\">\
             <input type=\"hidden\" name=\"authorization\" value=\"{id}\">\
             <p>Act as:</p>{options}\
             <button type=\"submit\" name=\"decision\" value=\"approve\">Approve</button>\
             <button type=\"submit\" name=\"decision\" value=\"deny\">Deny</button></form>",
            host = escape(&host),
            id = pending.id
        ),
        &source,
    )
}

#[derive(Deserialize)]
pub(crate) struct DecisionForm {
    authorization: Uuid,
    decision: String,
    agent_id: Option<Uuid>,
}

/// `POST /identity/v1/oauth/consent`: the person approves or refuses.
pub(crate) async fn decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<DecisionForm>,
) -> Response {
    // Only the consent screen itself may decide.
    let from_elsewhere = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|site| !matches!(site, "same-origin" | "none"));
    if from_elsewhere {
        return error_page(
            StatusCode::FORBIDDEN,
            "Decide on the page this service showed you.",
        );
    }
    let pending = match pending(&state.pool, &headers, form.authorization).await {
        Ok(Some(pending)) => pending,
        Ok(None) => {
            return error_page(
                StatusCode::NOT_FOUND,
                "This sign-in expired, or it was started in another browser. Start again from the application.",
            );
        }
        Err(error) => {
            tracing::error!(%error, "reading an authorization failed");
            return error_page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something failed. Try again.",
            );
        }
    };
    let approve = form.decision == "approve";
    let code = format!("{CODE_MARKER}{}", random_base62(43));
    let decided: Result<Option<(String, Option<String>)>, sqlx::Error> = async {
        let mut transaction = db::begin_change(&state.pool, DECIDE_OPERATION, None).await?;
        let agent = match (approve, form.agent_id) {
            (true, Some(agent_id)) => {
                // The agent must still be the person's and enabled.
                sqlx::query_scalar::<_, Uuid>(
                    "SELECT agent_id FROM known_agents
                     WHERE agent_id = $1 AND owner_id = $2
                       AND disabled_at IS NULL AND deleted_at IS NULL",
                )
                .bind(agent_id)
                .bind(pending.user_id)
                .fetch_optional(&mut *transaction)
                .await?
            }
            _ => None,
        };
        let row = if approve && agent.is_some() {
            sqlx::query_as::<_, (String, Option<String>)>(
                "UPDATE oauth_authorizations
                 SET agent_id = $2, decided_at = now(), code_hash = $3,
                     code_expires_at = now() + make_interval(secs => $4)
                 WHERE id = $1 AND decided_at IS NULL
                 RETURNING redirect_uri, client_state",
            )
            .bind(pending.id)
            .bind(agent)
            .bind(hash_key(&code))
            .bind(CODE_SECONDS as f64)
            .fetch_optional(&mut *transaction)
            .await?
        } else if approve {
            // An agent that is not the person's: nothing is decided.
            None
        } else {
            sqlx::query_as::<_, (String, Option<String>)>(
                "UPDATE oauth_authorizations SET denied_at = now(), decided_at = now()
                 WHERE id = $1 AND decided_at IS NULL
                 RETURNING redirect_uri, client_state",
            )
            .bind(pending.id)
            .fetch_optional(&mut *transaction)
            .await?
        };
        transaction.commit().await?;
        Ok(row)
    }
    .await;
    let (redirect_uri, client_state) = match decided {
        Ok(Some(row)) => row,
        Ok(None) => {
            return error_page(
                StatusCode::BAD_REQUEST,
                "Choose one of your agents, or this sign-in was already decided.",
            );
        }
        Err(error) => {
            tracing::error!(%error, "deciding an authorization failed");
            return error_page(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something failed. Try again.",
            );
        }
    };
    let mut response = if approve {
        match Url::parse(&redirect_uri) {
            Ok(mut url) => {
                {
                    let mut query = url.query_pairs_mut();
                    query.append_pair("code", &code);
                    if let Some(state) = &client_state {
                        query.append_pair("state", state);
                    }
                }
                Redirect::to(url.as_str()).into_response()
            }
            Err(_) => error_page(
                StatusCode::BAD_REQUEST,
                "The client's redirect is not valid.",
            ),
        }
    } else {
        error_redirect(
            &redirect_uri,
            client_state.as_deref(),
            "access_denied",
            "the person refused",
        )
    };
    response
        .headers_mut()
        .insert(header::SET_COOKIE, cookie(&state, "", 0));
    response
}

#[derive(FromRow)]
struct Redeemable {
    id: Uuid,
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    user_id: Uuid,
    provider_id: Uuid,
    agent_id: Uuid,
}

/// Spends a connected client's one-time code for a session of the agent its
/// person chose. Returns the session token and who it signs in.
pub async fn redeem(
    pool: &PgPool,
    sessions_policy: SessionPolicy,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
    client_id: &str,
    user_agent: Option<&str>,
) -> Result<Result<(String, SessionHolder), RedeemError>, sqlx::Error> {
    let hash = hash_key(code);
    let mut transaction = db::begin_change(pool, REDEEM_OPERATION, None).await?;
    let Some(grant) = sqlx::query_as::<_, Redeemable>(
        "SELECT id, client_id, redirect_uri, code_challenge, user_id, provider_id, agent_id
         FROM oauth_authorizations
         WHERE code_hash = $1 AND code_used_at IS NULL AND code_expires_at > now()
           AND agent_id IS NOT NULL AND user_id IS NOT NULL
         FOR UPDATE",
    )
    .bind(&hash)
    .fetch_optional(&mut *transaction)
    .await?
    else {
        // A code that came back after it was spent was copied: the sessions
        // it opened end.
        let replayed = sqlx::query(
            "UPDATE sessions SET revoked_at = now(), revoked_reason = 'reused'
             WHERE revoked_at IS NULL AND oauth_authorization_id IN
                   (SELECT id FROM oauth_authorizations
                    WHERE code_hash = $1 AND code_used_at IS NOT NULL)",
        )
        .bind(&hash)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        transaction.commit().await?;
        if replayed > 0 {
            tracing::warn!("a spent authorization code came back; its sessions are revoked");
        }
        return Ok(Err(RedeemError::Invalid));
    };
    // The code is spent whatever happens next.
    sqlx::query("UPDATE oauth_authorizations SET code_used_at = now() WHERE id = $1")
        .bind(grant.id)
        .execute(&mut *transaction)
        .await?;
    let outcome = if grant.client_id != client_id || grant.redirect_uri != redirect_uri {
        Err(RedeemError::Invalid)
    } else if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != grant.code_challenge {
        Err(RedeemError::Verifier)
    } else {
        // The person and the agent must be as active as when they approved.
        let row: Option<(String, Uuid)> = sqlx::query_as(
            "SELECT a.instance_role, k.project_id
             FROM accounts a, known_agents k
             WHERE a.user_id = $1 AND a.status = 'active' AND a.deleted_at IS NULL
               AND k.agent_id = $2 AND k.owner_id = $1
               AND k.disabled_at IS NULL AND k.deleted_at IS NULL",
        )
        .bind(grant.user_id)
        .bind(grant.agent_id)
        .fetch_optional(&mut *transaction)
        .await?;
        match row {
            None => Err(RedeemError::Disabled),
            Some((role, project_id)) => {
                let (token, session_id) = sessions::create_delegated(
                    &mut transaction,
                    sessions_policy,
                    grant.user_id,
                    grant.provider_id,
                    user_agent,
                    sessions::Grant {
                        agent_id: grant.agent_id,
                        client_id: &grant.client_id,
                        authorization_id: grant.id,
                    },
                )
                .await?;
                Ok((
                    token,
                    SessionHolder {
                        session_id,
                        user_id: grant.user_id,
                        provider_id: grant.provider_id,
                        instance_role: sessions::role(&role),
                        delegation: Some(sessions::Delegation {
                            agent_id: grant.agent_id,
                            project_id,
                        }),
                    },
                ))
            }
        }
    };
    transaction.commit().await?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::valid_redirect;

    #[test]
    fn redirects_are_https_loopback_or_an_app_scheme() {
        for good in [
            "https://client.example/callback",
            "http://localhost:8123/callback",
            "http://127.0.0.1:9/cb",
            "cursor://anysphere.cursor-mcp/oauth/callback",
            "com.example.app:/callback",
        ] {
            assert!(valid_redirect(good), "{good}");
        }
        for bad in [
            "http://client.example/callback",
            "https://client.example/callback#fragment",
            "https://user:pass@client.example/callback",
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "client.example/callback",
            "",
        ] {
            assert!(!valid_redirect(bad), "{bad}");
        }
    }
}
