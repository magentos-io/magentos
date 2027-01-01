//! `POST /identity/v1/token`: credentials in, access tokens out.
//!
//! Three grants:
//! - RFC 8693 token exchange, whose subject token is an agent key (`mag_…`)
//!   or the operator token;
//! - `authorization_code`, the one-time code a sign-in handed to the client,
//!   with its PKCE verifier (see [`crate::login`]);
//! - `refresh_token`, a session token (`mis_…`), spent for the next one;
//! - RFC 8628 `device_code`, which a device polls with (see [`crate::device`]).
//!
//! The answer and its errors follow RFC 6749 section 5, so any OAuth client
//! library understands them.
//!
//! A browser console asks for **cookie mode** with the header
//! `X-Magentos-Session: cookie`: its session token then travels only in an
//! `HttpOnly; SameSite=Strict` cookie scoped to the service's `/v1` routes,
//! out of reach of the page's scripts, and refreshes and logouts read it
//! from there. A page elsewhere can neither set that header without the
//! service agreeing to CORS, which it never does, nor send the cookie.

use axum::{
    Form, Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use magentos_auth_token::{
    ACCESS_TOKEN_AUDIENCE, ACCESS_TOKEN_TYPE, AccessClaims, TOKEN_EXCHANGE_GRANT, TokenKind,
};
use magentos_contracts::{
    AGENT_TOKEN_MARKER, AUTHORIZATION_CODE_GRANT, DEVICE_CODE_GRANT, ProjectId,
    REFRESH_TOKEN_GRANT, SERVICE_KEY_MARKER, TokenResponse,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use std::borrow::Cow;

use crate::{
    agents,
    device::{self, PollError},
    login, oauth,
    routes::AppState,
    sessions::{self, SessionHolder},
};

/// SHA-256 of the operator token, compared in constant time.
#[derive(Clone)]
pub struct OperatorToken([u8; 32]);

impl OperatorToken {
    /// Hashes a configured operator token.
    pub fn new(token: &str) -> Self {
        Self(Sha256::digest(token.as_bytes()).into())
    }

    fn matches(&self, presented: &str) -> bool {
        let presented: [u8; 32] = Sha256::digest(presented.as_bytes()).into();
        presented.ct_eq(&self.0).into()
    }
}

impl std::fmt::Debug for OperatorToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("OperatorToken(..)")
    }
}

/// The form a client posts.
#[derive(Debug, Deserialize)]
pub struct TokenRequest {
    grant_type: String,
    subject_token: Option<String>,
    subject_token_type: Option<String>,
    code: Option<String>,
    code_verifier: Option<String>,
    redirect_uri: Option<String>,
    refresh_token: Option<String>,
    device_code: Option<String>,
    client_id: Option<String>,
}

/// The form of `POST /identity/v1/logout`.
#[derive(Debug, Deserialize)]
pub struct LogoutRequest {
    /// The session token; in cookie mode, the cookie's.
    refresh_token: Option<String>,
}

/// Header with which a browser asks for cookie mode.
pub const SESSION_MODE_HEADER: &str = "x-magentos-session";
/// Cookie that carries the session token in cookie mode.
pub const SESSION_COOKIE: &str = "magentos_session";

/// Whether the request asks for cookie mode.
fn cookie_mode(headers: &HeaderMap) -> bool {
    headers
        .get(SESSION_MODE_HEADER)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"cookie"))
}

/// The session token of the request's cookie, if any.
fn session_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value.to_owned())
}

/// The `Set-Cookie` that keeps `token`, or that forgets it when `None`.
fn set_session_cookie(state: &AppState, token: Option<&str>) -> HeaderValue {
    let issuer = url::Url::parse(&state.issuer).ok();
    let path = issuer
        .as_ref()
        .map(|issuer| format!("{}/v1", issuer.path().trim_end_matches('/')))
        .unwrap_or_else(|| "/identity/v1".to_owned());
    let secure = if issuer.is_some_and(|issuer| issuer.scheme() == "https") {
        "; Secure"
    } else {
        ""
    };
    let (value, max_age) = match token {
        Some(token) => (token, state.sign_in.sessions.max_lifetime.num_seconds()),
        None => ("", 0),
    };
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={value}; Path={path}; Max-Age={max_age}; HttpOnly; SameSite=Strict{secure}"
    ))
    .expect("session tokens and paths are header-safe")
}

/// An OAuth error answer.
#[derive(Debug)]
struct OAuthError {
    status: StatusCode,
    error: &'static str,
    description: Cow<'static, str>,
}

impl OAuthError {
    fn bad_request(error: &'static str, description: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            error,
            description: description.into(),
        }
    }

    fn invalid_request(description: &'static str) -> Self {
        Self::bad_request("invalid_request", description)
    }

    fn invalid_grant(description: &'static str) -> Self {
        Self::bad_request("invalid_grant", description)
    }

    fn server_error() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            error: "server_error",
            description: "the token could not be issued".into(),
        }
    }
}

impl IntoResponse for OAuthError {
    fn into_response(self) -> Response {
        let body = Json(serde_json::json!({
            "error": self.error,
            "error_description": self.description,
        }));
        (self.status, [(header::CACHE_CONTROL, "no-store")], body).into_response()
    }
}

/// Whether the operator token works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorMode {
    /// Nobody signs in through a provider yet: the token bootstraps the
    /// deployment.
    Bootstrap,
    /// People sign in through providers: the token is refused.
    Disabled,
    /// People sign in through providers, but the recovery switch is on: the
    /// token works, and every use is logged as an error.
    Recovery,
}

impl AppState {
    /// Whether the operator token works now.
    pub fn operator_mode(&self) -> OperatorMode {
        if self.providers.list().is_empty() {
            OperatorMode::Bootstrap
        } else if self.operator_recovery {
            OperatorMode::Recovery
        } else {
            OperatorMode::Disabled
        }
    }

    fn is_operator_token(&self, credential: &str) -> bool {
        self.operator_token
            .as_ref()
            .is_some_and(|operator| operator.matches(credential))
    }
}

/// Who a credential stands for.
enum Holder {
    Operator {
        recovery: bool,
    },
    Agent {
        agent_id: Uuid,
        project_id: ProjectId,
        key_id: Uuid,
    },
    Service {
        key_id: Uuid,
        scopes: Vec<String>,
    },
}

/// `POST /identity/v1/token`.
pub(crate) async fn exchange(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(mut request): Form<TokenRequest>,
) -> Response {
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok());
    let cookie_mode = cookie_mode(&headers);
    if cookie_mode && request.refresh_token.is_none() {
        request.refresh_token = session_cookie(&headers);
    }
    let session_grant = matches!(
        request.grant_type.as_str(),
        AUTHORIZATION_CODE_GRANT | REFRESH_TOKEN_GRANT | DEVICE_CODE_GRANT
    );
    let answer = match request.grant_type.as_str() {
        TOKEN_EXCHANGE_GRANT => issue(&state, request).await,
        AUTHORIZATION_CODE_GRANT => sign_in(&state, request, user_agent).await,
        REFRESH_TOKEN_GRANT => refresh(&state, request).await,
        DEVICE_CODE_GRANT => device_tokens(&state, request, user_agent).await,
        _ => Err(OAuthError::bad_request(
            "unsupported_grant_type",
            "the grant type must be token exchange, authorization_code, refresh_token, or device_code",
        )),
    };
    let mut response = match answer {
        Ok(mut answer) => {
            let cookie = if cookie_mode {
                answer.refresh_token.take()
            } else {
                None
            };
            let mut response =
                ([(header::CACHE_CONTROL, "no-store")], Json(&answer)).into_response();
            if let Some(token) = cookie {
                response
                    .headers_mut()
                    .insert(header::SET_COOKIE, set_session_cookie(&state, Some(&token)));
            }
            response
        }
        Err(error) => error.into_response(),
    };
    // A session that ended leaves no cookie behind.
    if cookie_mode && session_grant && !response.status().is_success() {
        response
            .headers_mut()
            .insert(header::SET_COOKIE, set_session_cookie(&state, None));
    }
    response
}

/// `POST /identity/v1/logout`: ends the session of a session token. Always
/// `204`, so it says nothing about the token.
pub(crate) async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(request): Form<LogoutRequest>,
) -> Response {
    let cookie_mode = cookie_mode(&headers);
    let token = request
        .refresh_token
        .or_else(|| cookie_mode.then(|| session_cookie(&headers)).flatten());
    let ended = match token {
        Some(token) => sessions::logout(&state.pool, token.trim()).await,
        None => Ok(()),
    };
    let mut response = match ended {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            tracing::error!(%error, "ending a session failed");
            return OAuthError::server_error().into_response();
        }
    };
    if cookie_mode {
        response
            .headers_mut()
            .insert(header::SET_COOKIE, set_session_cookie(&state, None));
    }
    response
}

fn required<'a>(value: &'a Option<String>, name: &'static str) -> Result<&'a str, OAuthError> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| OAuthError::invalid_request(name))
}

fn database(error: sqlx::Error) -> OAuthError {
    tracing::error!(%error, "a session query failed");
    OAuthError::server_error()
}

/// The access token of a signed-in person, with their next session token.
async fn user_tokens(
    state: &AppState,
    refresh_token: Option<String>,
    holder: SessionHolder,
) -> Result<TokenResponse, OAuthError> {
    let ttl = state.access_token_ttl.as_secs();
    let access_token = state
        .keys
        .signing_key()
        .await
        .sign(&holder.claims(&state.issuer, ttl))
        .map_err(|error| {
            tracing::error!(%error, "signing an access token failed");
            OAuthError::server_error()
        })?;
    Ok(TokenResponse {
        access_token,
        issued_token_type: None,
        token_type: "Bearer".to_owned(),
        expires_in: ttl,
        refresh_token,
    })
}

async fn sign_in(
    state: &AppState,
    request: TokenRequest,
    user_agent: Option<&str>,
) -> Result<TokenResponse, OAuthError> {
    let code = required(&request.code, "code is required")?;
    let verifier = required(&request.code_verifier, "code_verifier is required")?;
    let redirect_uri = required(&request.redirect_uri, "redirect_uri is required")?;
    // A connected client names itself; the console and the CLI do not.
    let redeemed = match request.client_id.as_deref().map(str::trim) {
        Some(client_id) if !client_id.is_empty() => {
            oauth::redeem(
                &state.pool,
                state.sign_in.sessions,
                code,
                verifier,
                redirect_uri,
                client_id,
                user_agent,
            )
            .await
        }
        _ => {
            login::redeem(
                &state.pool,
                state.sign_in.sessions,
                code,
                verifier,
                redirect_uri,
                user_agent,
            )
            .await
        }
    };
    let (token, holder) = redeemed.map_err(database)?.map_err(|error| {
        tracing::info!(%error, "a sign-in code was refused");
        OAuthError::invalid_grant("the code is not valid")
    })?;
    user_tokens(state, Some(token), holder).await
}

async fn refresh(state: &AppState, request: TokenRequest) -> Result<TokenResponse, OAuthError> {
    let token = required(&request.refresh_token, "refresh_token is required")?;
    let (next, holder) = sessions::refresh(&state.pool, state.sign_in.sessions, token)
        .await
        .map_err(database)?
        .map_err(|error| {
            tracing::info!(%error, "a session token was refused");
            OAuthError::invalid_grant("the session ended; sign in again")
        })?;
    user_tokens(state, next, holder).await
}

async fn device_tokens(
    state: &AppState,
    request: TokenRequest,
    user_agent: Option<&str>,
) -> Result<TokenResponse, OAuthError> {
    let device_code = required(&request.device_code, "device_code is required")?;
    let (token, holder) =
        device::poll(&state.pool, state.sign_in.sessions, device_code, user_agent)
            .await
            .map_err(database)?
            .map_err(|error| match error {
                PollError::Pending => OAuthError::bad_request(
                    "authorization_pending",
                    "the person has not signed in yet",
                ),
                PollError::SlowDown => {
                    OAuthError::bad_request("slow_down", "poll less often: wait 5 more seconds")
                }
                PollError::Expired => {
                    OAuthError::bad_request("expired_token", "the device code expired; start again")
                }
                PollError::Denied(reason) => OAuthError::bad_request("access_denied", reason),
                PollError::Invalid => OAuthError::invalid_grant("the device code is not valid"),
            })?;
    user_tokens(state, Some(token), holder).await
}

async fn issue(state: &AppState, request: TokenRequest) -> Result<TokenResponse, OAuthError> {
    if request
        .subject_token_type
        .as_deref()
        .is_some_and(|kind| kind != ACCESS_TOKEN_TYPE)
    {
        return Err(OAuthError::invalid_request(
            "subject_token_type must be an access token",
        ));
    }
    let credential = request
        .subject_token
        .as_deref()
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| OAuthError::invalid_request("subject_token is required"))?;
    if state.operator_mode() == OperatorMode::Disabled && state.is_operator_token(credential) {
        tracing::warn!("refused the operator token: people sign in through identity providers");
        return Err(OAuthError::invalid_request(
            "the operator token is disabled once sign-in is configured: sign in with magentos login",
        ));
    }

    let claims = claims_for(state, credential)
        .await
        .map_err(|error| {
            tracing::error!(%error, "looking up a credential failed");
            OAuthError::server_error()
        })?
        .ok_or_else(|| OAuthError::invalid_request("the subject token is not valid"))?;
    if claims.recovery {
        tracing::error!("issued an access token for the operator token, in recovery");
    } else if claims.kind == TokenKind::Operator {
        tracing::warn!("issued an access token for the operator token");
    }
    let access_token = state
        .keys
        .signing_key()
        .await
        .sign(&claims)
        .map_err(|error| {
            tracing::error!(%error, "signing an access token failed");
            OAuthError::server_error()
        })?;
    Ok(TokenResponse {
        access_token,
        issued_token_type: Some(ACCESS_TOKEN_TYPE.to_owned()),
        token_type: "Bearer".to_owned(),
        expires_in: state.access_token_ttl.as_secs(),
        refresh_token: None,
    })
}

/// The claims an access token for `credential` carries, or `None` when the
/// credential is not valid: an agent key that is live and whose agent may
/// act, a service key that is live (its tokens carry its scopes), or the
/// operator token when one is configured and works (see [`OperatorMode`]).
pub(crate) async fn claims_for(
    state: &AppState,
    credential: &str,
) -> Result<Option<AccessClaims>, sqlx::Error> {
    let holder = if credential.starts_with(SERVICE_KEY_MARKER) {
        match crate::service_keys::authenticate(&state.pool, credential).await? {
            Some((key_id, scopes)) => Holder::Service { key_id, scopes },
            None => return Ok(None),
        }
    } else if credential.starts_with(AGENT_TOKEN_MARKER) {
        match agents::authenticate(&state.pool, credential).await? {
            Some((agent, key_id)) => Holder::Agent {
                agent_id: agent.agent_id.0,
                project_id: agent.project_id,
                key_id,
            },
            None => return Ok(None),
        }
    } else if state.is_operator_token(credential) {
        match state.operator_mode() {
            OperatorMode::Bootstrap => Holder::Operator { recovery: false },
            OperatorMode::Recovery => Holder::Operator { recovery: true },
            OperatorMode::Disabled => return Ok(None),
        }
    } else {
        return Ok(None);
    };

    let ttl = state.access_token_ttl.as_secs();
    let now = Utc::now().timestamp();
    let mut scopes = Vec::new();
    let (kind, id, project, sid, recovery) = match holder {
        Holder::Operator { recovery } => (TokenKind::Operator, None, None, None, recovery),
        Holder::Service {
            key_id,
            scopes: granted,
        } => {
            scopes = granted;
            (TokenKind::Service, Some(key_id), None, Some(key_id), false)
        }
        Holder::Agent {
            agent_id,
            project_id,
            key_id,
        } => (
            TokenKind::Agent,
            Some(agent_id),
            Some(project_id),
            Some(key_id),
            false,
        ),
    };
    Ok(Some(AccessClaims {
        iss: state.issuer.clone(),
        aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
        sub: AccessClaims::subject(kind, id),
        iat: now,
        exp: now + i64::try_from(ttl).unwrap_or(i64::MAX),
        jti: Uuid::new_v4(),
        kind,
        sid,
        project,
        idp: None,
        recovery,
        instance_role: None,
        act: None,
        scopes,
    }))
}
