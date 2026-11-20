//! `POST /identity/v1/token`: credentials in, access tokens out.
//!
//! The one grant so far is RFC 8693 token exchange: the subject token is an
//! agent key (`mag_…`) or the operator token. The answer and its errors
//! follow RFC 6749 section 5, so any OAuth client library understands them.

use axum::{
    Form, Json,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use magentos_auth_token::{
    ACCESS_TOKEN_AUDIENCE, ACCESS_TOKEN_TYPE, AccessClaims, TOKEN_EXCHANGE_GRANT, TokenKind,
};
use magentos_contracts::{AGENT_TOKEN_MARKER, ProjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::{agents, routes::AppState};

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
}

/// A successful answer.
#[derive(Debug, Deserialize, Serialize)]
pub struct TokenResponse {
    /// The access token.
    pub access_token: String,
    /// Always [`ACCESS_TOKEN_TYPE`].
    pub issued_token_type: String,
    /// Always `Bearer`.
    pub token_type: String,
    /// Seconds until it expires.
    pub expires_in: u64,
}

/// An OAuth error answer.
#[derive(Debug)]
struct OAuthError {
    status: StatusCode,
    error: &'static str,
    description: &'static str,
}

impl OAuthError {
    fn invalid_request(description: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            error: "invalid_request",
            description,
        }
    }

    fn server_error() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            error: "server_error",
            description: "the token could not be issued",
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

/// Who a credential stands for.
enum Holder {
    Operator,
    Agent {
        agent_id: Uuid,
        project_id: ProjectId,
        key_id: Uuid,
    },
}

/// `POST /identity/v1/token`.
pub(crate) async fn exchange(
    State(state): State<AppState>,
    Form(request): Form<TokenRequest>,
) -> Response {
    match issue(&state, request).await {
        Ok(response) => ([(header::CACHE_CONTROL, "no-store")], Json(response)).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn issue(state: &AppState, request: TokenRequest) -> Result<TokenResponse, OAuthError> {
    if request.grant_type != TOKEN_EXCHANGE_GRANT {
        return Err(OAuthError {
            status: StatusCode::BAD_REQUEST,
            error: "unsupported_grant_type",
            description: "the grant type must be token exchange",
        });
    }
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

    let claims = claims_for(state, credential)
        .await
        .map_err(|error| {
            tracing::error!(%error, "looking up a credential failed");
            OAuthError::server_error()
        })?
        .ok_or_else(|| OAuthError::invalid_request("the subject token is not valid"))?;
    if claims.kind == TokenKind::Operator {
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
        issued_token_type: ACCESS_TOKEN_TYPE.to_owned(),
        token_type: "Bearer".to_owned(),
        expires_in: state.access_token_ttl.as_secs(),
    })
}

/// The claims an access token for `credential` carries, or `None` when the
/// credential is not valid: an agent key that is live and whose agent may
/// act, or the operator token when one is configured.
pub(crate) async fn claims_for(
    state: &AppState,
    credential: &str,
) -> Result<Option<AccessClaims>, sqlx::Error> {
    let holder = if credential.starts_with(AGENT_TOKEN_MARKER) {
        match agents::authenticate(&state.pool, credential).await? {
            Some((agent, key_id)) => Holder::Agent {
                agent_id: agent.agent_id.0,
                project_id: agent.project_id,
                key_id,
            },
            None => return Ok(None),
        }
    } else if state
        .operator_token
        .as_ref()
        .is_some_and(|operator| operator.matches(credential))
    {
        Holder::Operator
    } else {
        return Ok(None);
    };

    let ttl = state.access_token_ttl.as_secs();
    let now = Utc::now().timestamp();
    let (kind, id, project, sid) = match holder {
        Holder::Operator => (TokenKind::Operator, None, None, None),
        Holder::Agent {
            agent_id,
            project_id,
            key_id,
        } => (
            TokenKind::Agent,
            Some(agent_id),
            Some(project_id),
            Some(key_id),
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
        recovery: false,
        instance_role: None,
    }))
}
