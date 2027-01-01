//! The service's HTTP routes, all under [`PATH_PREFIX`] but `/healthz`, so a
//! gateway such as the API forwards one prefix unchanged.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use jsonwebtoken::jwk::JwkSet;
use magentos_auth_token::{
    AccessClaims, AccessTokenVerifier, InstanceRole, JWKS_PATH, KeySource, TokenKind, VerifyError,
    is_access_token,
};
use magentos_contracts::{
    AgentId, AgentTokenId, CreateAccountRequest, IssueAgentTokenRequest, IssueServiceKeyRequest,
    ListAccountsResponse, ListAgentTokensResponse, ListServiceKeysResponse, ServiceKeyId,
    UpdateAccountRequest, UserId, validate_issue_service_key,
};
use sqlx::PgPool;

use crate::{
    accounts::{self, AccountError},
    agents, connected,
    error::IdentityError,
    keys::KeyRing,
    login::SignInPolicy,
    providers::Providers,
    service_keys,
    sessions::SessionPolicy,
    token::OperatorToken,
};

/// Where every route but `/healthz` lives.
pub const PATH_PREFIX: &str = "/identity";
/// How long clients may cache the JWKS. Far below the publication lead of a
/// new key, so a cache never misses one.
const JWKS_MAX_AGE_SECONDS: u32 = 60;
const MAX_IDEMPOTENCY_KEY_LENGTH: usize = 255;

/// What every handler shares.
#[derive(Clone)]
pub struct AppState {
    /// The identity database.
    pub pool: PgPool,
    /// The signing keys.
    pub keys: Arc<KeyRing>,
    /// Verifies the access tokens of management requests, with [`Self::keys`].
    pub verifier: Arc<AccessTokenVerifier>,
    /// The `iss` of the tokens this service issues.
    pub issuer: String,
    /// How long an access token lasts.
    pub access_token_ttl: Duration,
    /// The operator token, when one is configured.
    pub operator_token: Option<OperatorToken>,
    /// Whether the operator token still works once people sign in through
    /// providers: the recovery switch.
    pub operator_recovery: bool,
    /// The identity providers people sign in through.
    pub providers: Arc<Providers>,
    /// Where sign-ins may send codes, who administers, and session lengths.
    pub sign_in: Arc<SignInPolicy>,
}

impl AppState {
    /// State over `pool` and `keys`, verifying its own tokens without HTTP.
    pub fn new(
        pool: PgPool,
        keys: Arc<KeyRing>,
        issuer: String,
        access_token_ttl: Duration,
        operator_token: Option<OperatorToken>,
    ) -> Self {
        let verifier = Arc::new(AccessTokenVerifier::with_key_source(
            &issuer,
            Arc::new(OwnKeys(keys.clone())),
        ));
        let sign_in = Arc::new(SignInPolicy {
            callback: format!("{issuer}/v1/oidc/callback"),
            redirect_origins: url::Url::parse(&issuer)
                .map(|url| vec![url.origin()])
                .unwrap_or_default(),
            bootstrap_admins: Vec::new(),
            sessions: SessionPolicy {
                idle_timeout: chrono::Duration::days(14),
                max_lifetime: chrono::Duration::days(90),
            },
            oauth_resources: Vec::new(),
        });
        Self {
            pool,
            keys,
            verifier,
            issuer,
            access_token_ttl,
            operator_token,
            operator_recovery: false,
            providers: Arc::new(Providers::none()),
            sign_in,
        }
    }

    /// The same state, accepting the operator token even once people sign in
    /// through providers when `recovery` is set.
    pub fn with_operator_recovery(mut self, recovery: bool) -> Self {
        self.operator_recovery = recovery;
        self
    }

    /// The same state, signing people in through `providers` under `policy`.
    pub fn with_sign_in(mut self, providers: Arc<Providers>, policy: SignInPolicy) -> Self {
        self.providers = providers;
        self.sign_in = Arc::new(policy);
        self
    }
}

/// The service's own published keys, read without a round trip.
struct OwnKeys(Arc<KeyRing>);

#[async_trait]
impl KeySource for OwnKeys {
    async fn fetch(&self) -> Result<JwkSet, VerifyError> {
        serde_json::from_value(self.0.jwks().await)
            .map_err(|error| VerifyError::KeysUnavailable(error.to_string()))
    }
}

/// Builds the service's routes.
pub fn router(state: AppState) -> Router {
    let identity = Router::new()
        .route(&format!("/{JWKS_PATH}"), get(jwks))
        .route("/v1/token", post(crate::token::exchange))
        .route("/v1/logout", post(crate::token::logout))
        .route("/v1/providers", get(crate::login::list_providers))
        .route("/v1/login/{slug}", get(crate::login::start))
        .route("/v1/oidc/callback", get(crate::login::callback))
        .route(
            "/.well-known/oauth-authorization-server",
            get(crate::oauth::metadata),
        )
        // Clients that look under an issuer with a path try this name too.
        .route(
            "/.well-known/openid-configuration",
            get(crate::oauth::metadata),
        )
        .route("/v1/oauth/register", post(crate::oauth::register))
        .route("/v1/oauth/authorize", get(crate::oauth::authorize))
        .route("/v1/oauth/login/{slug}", get(crate::oauth::login))
        .route(
            "/v1/oauth/consent",
            get(crate::oauth::consent).post(crate::oauth::decide),
        )
        .route("/v1/oauth/sessions", get(list_connected_sessions))
        .route(
            "/v1/oauth/sessions/{session_id}",
            delete(revoke_connected_session),
        )
        .route("/v1/device/authorize", post(crate::device::authorize))
        .route("/v1/device", get(crate::device::device_page))
        .route("/v1/device/login/{slug}", post(crate::device::login))
        .route(
            "/v1/agents/{agent_id}/tokens",
            post(issue_agent_token).get(list_agent_tokens),
        )
        .route("/v1/agent-tokens/{token_id}", delete(revoke_agent_token))
        .route(
            "/v1/service-keys",
            post(issue_service_key).get(list_service_keys),
        )
        .route("/v1/service-keys/{key_id}", delete(revoke_service_key))
        .route("/v1/users", post(create_user).get(list_users))
        .route("/v1/users/{user_id}", get(get_user).patch(update_user))
        .route("/v1/users/{user_id}/disable", post(disable_user));
    Router::new()
        .nest(PATH_PREFIX, identity)
        .route("/healthz", get(health))
        .with_state(state)
}

/// The public keys that verify access tokens.
async fn jwks(State(state): State<AppState>) -> Response {
    (
        [(
            header::CACHE_CONTROL,
            format!("public, max-age={JWKS_MAX_AGE_SECONDS}"),
        )],
        Json(state.keys.jwks().await),
    )
        .into_response()
}

async fn health() -> &'static str {
    "ok"
}

/// The verified holder of a management request's access token.
pub(crate) struct Caller(pub(crate) AccessClaims);

impl FromRequestParts<AppState> for Caller {
    type Rejection = IdentityError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                IdentityError::Unauthenticated(
                    "an Authorization: Bearer access token is required".to_owned(),
                )
            })?;
        // A credential, such as the operator token a console was given, is
        // checked as the token endpoint would, without minting a token.
        if !is_access_token(token) {
            return crate::token::claims_for(state, token)
                .await?
                .map(Self)
                .ok_or_else(|| {
                    IdentityError::Unauthenticated("the bearer token is not valid".to_owned())
                });
        }
        let claims = state.verifier.verify(token).await.map_err(|error| {
            IdentityError::Unauthenticated(format!("the access token is not valid: {error}"))
        })?;
        Ok(Self(claims))
    }
}

impl Caller {
    /// The person a console or CLI token signs in. Connected sessions are
    /// each person's own: not the operator's, not an agent's.
    fn person(&self) -> Result<uuid::Uuid, IdentityError> {
        match (self.0.kind, self.0.subject_id()) {
            (TokenKind::User, Some(user_id)) => Ok(user_id),
            _ => Err(IdentityError::Forbidden(
                "only a signed-in person has connected sessions".to_owned(),
            )),
        }
    }

    /// Only the operator and administrators manage agent keys and accounts
    /// for now; organization admins will, within their organizations, once
    /// roles exist.
    fn require_administrator(&self) -> Result<(), IdentityError> {
        let administers = match self.0.kind {
            TokenKind::Operator => true,
            TokenKind::User => self.0.instance_role == Some(InstanceRole::Admin),
            TokenKind::Agent | TokenKind::Service => false,
        };
        if administers {
            Ok(())
        } else {
            Err(IdentityError::Forbidden(
                "this operation requires the operator or an administrator".to_owned(),
            ))
        }
    }
}

/// A JSON body, refused in the error envelope when it does not parse.
fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, IdentityError> {
    serde_json::from_slice(body).map_err(|error| IdentityError::Validation(error.to_string()))
}

/// Caller-supplied key that makes a mutation safe to retry.
pub(crate) struct IdempotencyKey(pub(crate) String);

impl<S: Send + Sync> FromRequestParts<S> for IdempotencyKey {
    type Rejection = IdentityError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let key = parts
            .headers
            .get("idempotency-key")
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                IdentityError::Validation("Idempotency-Key header is required".to_owned())
            })?;
        if key.len() > MAX_IDEMPOTENCY_KEY_LENGTH {
            return Err(IdentityError::Validation(format!(
                "Idempotency-Key must be at most {MAX_IDEMPOTENCY_KEY_LENGTH} characters"
            )));
        }
        Ok(Self(key.to_owned()))
    }
}

/// `GET /identity/v1/oauth/sessions`: the sessions of connected clients that
/// the caller approved.
async fn list_connected_sessions(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<impl IntoResponse, IdentityError> {
    let user_id = caller.person()?;
    Ok(Json(magentos_contracts::ListConnectedSessionsResponse {
        sessions: connected::list(&state.pool, user_id).await?,
    }))
}

/// `DELETE /identity/v1/oauth/sessions/{session_id}`: ends a session of a
/// connected client that the caller approved. The client's access token
/// lasts until it expires; its next refresh fails.
async fn revoke_connected_session(
    State(state): State<AppState>,
    caller: Caller,
    Path(session_id): Path<magentos_contracts::ConnectedSessionId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, IdentityError> {
    let user_id = caller.person()?;
    Ok(Json(
        connected::revoke(
            &state.pool,
            user_id,
            session_id,
            Some(&caller.0.sub),
            &idempotency_key,
        )
        .await?,
    ))
}

/// `POST /identity/v1/agents/{agent_id}/tokens`: issues a key, shown in this
/// response only. An empty body issues a key that never expires.
async fn issue_agent_token(
    State(state): State<AppState>,
    caller: Caller,
    Path(agent_id): Path<AgentId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    let request = if body.iter().all(u8::is_ascii_whitespace) {
        IssueAgentTokenRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|error| IdentityError::Validation(error.to_string()))?
    };
    let token = agents::issue_key(
        &state.pool,
        agent_id,
        &request,
        Some(&caller.0.sub),
        &idempotency_key,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(token)))
}

/// `GET /identity/v1/agents/{agent_id}/tokens`: an agent's keys, without secrets.
async fn list_agent_tokens(
    State(state): State<AppState>,
    caller: Caller,
    Path(agent_id): Path<AgentId>,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    Ok(Json(ListAgentTokensResponse {
        tokens: agents::list_keys(&state.pool, agent_id).await?,
    }))
}

/// `DELETE /identity/v1/agent-tokens/{token_id}`: revokes a key. Access
/// tokens already exchanged from it last until they expire.
async fn revoke_agent_token(
    State(state): State<AppState>,
    caller: Caller,
    Path(token_id): Path<AgentTokenId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    Ok(Json(
        agents::revoke_key(&state.pool, token_id, Some(&caller.0.sub), &idempotency_key).await?,
    ))
}

/// `POST /identity/v1/service-keys`: issues a key for a background service,
/// shown in this response only.
async fn issue_service_key(
    State(state): State<AppState>,
    caller: Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    let request: IssueServiceKeyRequest = parse(&body)?;
    validate_issue_service_key(&request)
        .map_err(|error| IdentityError::Validation(error.to_string()))?;
    let key = service_keys::issue_key(&state.pool, &request, Some(&caller.0.sub), &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(key)))
}

/// `GET /identity/v1/service-keys`: every service key, without secrets.
async fn list_service_keys(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    Ok(Json(ListServiceKeysResponse {
        keys: service_keys::list_keys(&state.pool).await?,
    }))
}

/// `DELETE /identity/v1/service-keys/{key_id}`: revokes a key. Access tokens
/// already exchanged from it last until they expire.
async fn revoke_service_key(
    State(state): State<AppState>,
    caller: Caller,
    Path(key_id): Path<ServiceKeyId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    Ok(Json(
        service_keys::revoke_key(&state.pool, key_id, Some(&caller.0.sub), &idempotency_key)
            .await?,
    ))
}

/// `POST /identity/v1/users`: invites a person by email.
async fn create_user(
    State(state): State<AppState>,
    caller: Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    let request: CreateAccountRequest = parse(&body)?;
    let account =
        accounts::create_account(&state.pool, &request, Some(&caller.0.sub), &idempotency_key)
            .await?;
    Ok((StatusCode::CREATED, Json(account)))
}

/// `GET /identity/v1/users`: every account, oldest first.
async fn list_users(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    Ok(Json(ListAccountsResponse {
        accounts: accounts::list_accounts(&state.pool).await?,
    }))
}

/// `GET /identity/v1/users/{user_id}`: one account.
async fn get_user(
    State(state): State<AppState>,
    caller: Caller,
    Path(user_id): Path<UserId>,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    let account = accounts::get_account(&state.pool, user_id)
        .await?
        .ok_or(AccountError::NotFound)?;
    Ok(Json(account))
}

/// `PATCH /identity/v1/users/{user_id}`: changes an email or display name.
async fn update_user(
    State(state): State<AppState>,
    caller: Caller,
    Path(user_id): Path<UserId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    body: axum::body::Bytes,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    let request: UpdateAccountRequest = parse(&body)?;
    let account = accounts::update_account(
        &state.pool,
        user_id,
        &request,
        Some(&caller.0.sub),
        &idempotency_key,
    )
    .await?;
    Ok(Json(account))
}

/// `POST /identity/v1/users/{user_id}/disable`: the account can no longer
/// sign in.
async fn disable_user(
    State(state): State<AppState>,
    caller: Caller,
    Path(user_id): Path<UserId>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, IdentityError> {
    caller.require_administrator()?;
    let account =
        accounts::disable_account(&state.pool, user_id, Some(&caller.0.sub), &idempotency_key)
            .await?;
    Ok(Json(account))
}
