//! Errors of the API, in the control plane's error envelope:
//! `{"code", "message", "retryable"}`.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use magentos_contracts::ValidationError;
use serde_json::json;
use thiserror::Error;

/// Why a request failed.
#[derive(Debug, Error)]
pub enum AnalyticsError {
    /// No valid access token.
    #[error("{0}")]
    Unauthenticated(String),
    /// The identity service could not be reached to check the token.
    #[error("the identity service is unavailable")]
    IdentityUnavailable,
    /// The token's holder may not do this.
    #[error("{0}")]
    Forbidden(String),
    /// The request is malformed.
    #[error(transparent)]
    Validation(#[from] ValidationError),
    /// The database failed.
    #[error("internal error")]
    Database(#[from] sqlx::Error),
}

impl IntoResponse for AnalyticsError {
    fn into_response(self) -> Response {
        let (status, code, retryable) = match &self {
            Self::Unauthenticated(_) => (StatusCode::UNAUTHORIZED, "UNAUTHENTICATED", false),
            Self::IdentityUnavailable => (StatusCode::SERVICE_UNAVAILABLE, "UNAVAILABLE", true),
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN", false),
            Self::Validation(_) => (StatusCode::BAD_REQUEST, "VALIDATION_FAILED", false),
            Self::Database(error) => {
                tracing::error!(%error, "a database call failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", true)
            }
        };
        let body = json!({"code": code, "message": self.to_string(), "retryable": retryable});
        (status, Json(body)).into_response()
    }
}
