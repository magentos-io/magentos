//! Errors of the management routes, in the control plane's error envelope:
//! `{"code", "message", "retryable"}`. The token endpoint answers in OAuth's
//! format instead (see `token`).

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use thiserror::Error;

use crate::{
    accounts::AccountError, agents::AgentKeyError, connected::ConnectedSessionError,
    db::CommandError, service_keys::ServiceKeyError,
};

/// Why a management request failed.
#[derive(Debug, Error)]
pub enum IdentityError {
    /// No valid access token.
    #[error("{0}")]
    Unauthenticated(String),
    /// The token's holder may not do this.
    #[error("{0}")]
    Forbidden(String),
    /// The request is malformed.
    #[error("{0}")]
    Validation(String),
    /// An agent key operation refused.
    #[error(transparent)]
    AgentKey(#[from] AgentKeyError),
    /// A service key operation refused.
    #[error(transparent)]
    ServiceKey(#[from] ServiceKeyError),
    /// An account operation refused.
    #[error(transparent)]
    Account(#[from] AccountError),
    /// Ending a connected session refused.
    #[error(transparent)]
    ConnectedSession(#[from] ConnectedSessionError),
    /// The Idempotency-Key was used for another request.
    #[error("the Idempotency-Key was already used for a different request")]
    KeyReused,
    /// The database failed.
    #[error("internal error")]
    Database(#[from] sqlx::Error),
}

impl<E: Into<IdentityError>> From<CommandError<E>> for IdentityError {
    fn from(error: CommandError<E>) -> Self {
        match error {
            CommandError::Database(error) => Self::Database(error),
            CommandError::KeyReused => Self::KeyReused,
            CommandError::Refused(error) => error.into(),
        }
    }
}

impl IntoResponse for IdentityError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::Unauthenticated(_) => (StatusCode::UNAUTHORIZED, "UNAUTHENTICATED"),
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
            Self::Validation(_) => (StatusCode::BAD_REQUEST, "VALIDATION_FAILED"),
            // Distinct from NOT_FOUND: right after the control plane creates
            // an agent, its event may not have arrived yet, and a retry helps.
            Self::AgentKey(AgentKeyError::AgentNotFound) => {
                (StatusCode::NOT_FOUND, "AGENT_UNKNOWN")
            }
            Self::AgentKey(AgentKeyError::KeyNotFound) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::AgentKey(AgentKeyError::AgentDisabled) => (StatusCode::CONFLICT, "CONFLICT"),
            Self::ServiceKey(ServiceKeyError::KeyNotFound) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::Account(AccountError::Invalid(_)) => {
                (StatusCode::BAD_REQUEST, "VALIDATION_FAILED")
            }
            Self::Account(AccountError::EmailTaken) => (StatusCode::CONFLICT, "EMAIL_TAKEN"),
            Self::Account(AccountError::NotFound) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::ConnectedSession(ConnectedSessionError::NotFound) => {
                (StatusCode::NOT_FOUND, "NOT_FOUND")
            }
            Self::KeyReused => (StatusCode::CONFLICT, "IDEMPOTENCY_KEY_REUSED"),
            Self::Database(error) => {
                tracing::error!(%error, "a database call failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR")
            }
        };
        let body = Json(json!({
            "code": code,
            "message": self.to_string(),
            "retryable": status.is_server_error(),
        }));
        (status, body).into_response()
    }
}
