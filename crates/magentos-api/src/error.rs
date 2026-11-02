//! HTTP error translation for domain and storage failures.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use magentos_storage::StorageError;
use serde_json::json;
use thiserror::Error;

/// Application errors exposed through the stable JSON error envelope.
#[derive(Debug, Error)]
pub(crate) enum ApiError {
    /// Request input failed shared contract validation.
    #[error("{0}")]
    Validation(String),
    /// A durable coordination operation failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Connection provider validation failed.
    #[error(transparent)]
    ConnectionProvider(#[from] ConnectionProviderError),
    /// OAuth provider configuration is absent or invalid.
    #[error("{0}")]
    OAuthConfiguration(String),
    /// OAuth provider token exchange failed.
    #[error("OAuth provider token exchange failed")]
    OAuthExchange(#[source] reqwest::Error),
}

impl ApiError {
    /// Converts validation errors without coupling routes to a specific error type.
    pub(crate) fn validation(error: impl std::fmt::Display) -> Self {
        Self::Validation(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            Self::Validation(_)
            | Self::ConnectionProvider(_)
            | Self::OAuthConfiguration(_)
            | Self::Storage(
                StorageError::InvalidLeaseDuration | StorageError::OAuthAuthorizationInvalid,
            ) => (StatusCode::BAD_REQUEST, "VALIDATION_FAILED"),
            Self::Storage(
                StorageError::TaskNotFound
                | StorageError::UserNotFound
                | StorageError::OrganizationNotFound
                | StorageError::ProjectNotFound,
            ) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::Storage(
                StorageError::TaskAlreadyClaimed
                | StorageError::TaskNotClaimable
                | StorageError::ConnectionNotUsable,
            ) => (StatusCode::CONFLICT, "CONFLICT"),
            Self::Storage(StorageError::IdempotencyKeyReused) => {
                (StatusCode::CONFLICT, "IDEMPOTENCY_KEY_REUSED")
            }
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
        };
        let body = Json(json!({
            "code": code,
            "message": self.to_string(),
            "retryable": status.is_server_error(),
        }));
        (status, body).into_response()
    }
}
use magentos_domain::ConnectionProviderError;
