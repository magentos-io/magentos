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
    /// The query names a metric or dimension that does not exist.
    #[error(transparent)]
    Query(#[from] crate::semantic::QueryError),
    /// The body cannot be read.
    #[error("{0}")]
    Malformed(String),
    /// Nothing is recorded under that name.
    #[error("{0}")]
    NotFound(String),
    /// The request contradicts what is recorded.
    #[error("{0}")]
    Conflict(String),
    /// A metric definition names what its source does not have.
    #[error(transparent)]
    Definition(#[from] crate::semantic::DefinitionError),
    /// The query ran past its time budget.
    #[error("the query took too long; narrow its range, grain, or grouping")]
    OverBudget,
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
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "NOT_FOUND", false),
            Self::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT", false),
            Self::Validation(_) | Self::Query(_) | Self::Definition(_) | Self::Malformed(_) => {
                (StatusCode::BAD_REQUEST, "VALIDATION_FAILED", false)
            }
            Self::OverBudget => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "QUERY_TOO_EXPENSIVE",
                false,
            ),
            Self::Database(error) => {
                tracing::error!(%error, "a database call failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", true)
            }
        };
        let body = json!({"code": code, "message": self.to_string(), "retryable": retryable});
        (status, Json(body)).into_response()
    }
}
