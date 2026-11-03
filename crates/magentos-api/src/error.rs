//! HTTP error translation for domain and storage failures.

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use magentos_domain::ConnectionProviderError;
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
                | StorageError::ProjectNotFound
                | StorageError::RepositoryNotFound
                | StorageError::ConnectionNotFound
                | StorageError::GroupNotFound
                | StorageError::GroupMemberNotFound
                | StorageError::TagNotFound,
            ) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::Storage(StorageError::StaleLeaseEpoch) => (StatusCode::CONFLICT, "STALE_LEASE"),
            Self::Storage(
                StorageError::TaskAlreadyClaimed
                | StorageError::TaskNotClaimable
                | StorageError::ConnectionNotUsable
                | StorageError::LeaseNotHeld
                | StorageError::LeaseExpired
                | StorageError::RetryBudgetExhausted
                | StorageError::ExternalTicketAlreadyLinked
                | StorageError::GroupNameTaken
                | StorageError::ResourceHasDependents,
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

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};
    use magentos_domain::ConnectionProviderError;
    use magentos_storage::StorageError;
    use serde_json::Value;

    use super::ApiError;

    async fn render(error: ApiError) -> (StatusCode, Value) {
        let response = error.into_response();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn validation_errors_are_bad_requests() {
        let (status, body) = render(ApiError::validation("name is required")).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "VALIDATION_FAILED");
        assert_eq!(body["message"], "name is required");
        assert_eq!(body["retryable"], false);
    }

    #[tokio::test]
    async fn invalid_lease_duration_is_a_validation_failure() {
        let (status, body) = render(StorageError::InvalidLeaseDuration.into()).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "VALIDATION_FAILED");
    }

    #[tokio::test]
    async fn missing_tasks_are_not_found() {
        let (status, body) = render(StorageError::TaskNotFound.into()).await;

        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "NOT_FOUND");
    }

    #[tokio::test]
    async fn missing_owners_and_projects_are_not_found() {
        for error in [
            StorageError::UserNotFound,
            StorageError::OrganizationNotFound,
            StorageError::ProjectNotFound,
            StorageError::RepositoryNotFound,
            StorageError::GroupNotFound,
            StorageError::GroupMemberNotFound,
            StorageError::TagNotFound,
        ] {
            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(body["code"], "NOT_FOUND");
        }
    }

    #[tokio::test]
    async fn unusable_connections_conflict() {
        let (status, body) = render(StorageError::ConnectionNotUsable.into()).await;

        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "CONFLICT");
    }

    #[tokio::test]
    async fn provider_errors_are_validation_failures() {
        let (status, body) = render(ConnectionProviderError::InvalidProviderKind.into()).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "VALIDATION_FAILED");
    }

    #[tokio::test]
    async fn lease_conflicts_are_not_retryable() {
        for error in [
            StorageError::TaskAlreadyClaimed,
            StorageError::TaskNotClaimable,
        ] {
            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["code"], "CONFLICT");
            assert_eq!(body["retryable"], false);
        }
    }

    #[tokio::test]
    async fn stale_epochs_have_their_own_code() {
        let (status, body) = render(StorageError::StaleLeaseEpoch.into()).await;

        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "STALE_LEASE");
        assert_eq!(body["retryable"], false);
    }

    #[tokio::test]
    async fn lease_and_budget_failures_conflict() {
        for error in [
            StorageError::LeaseNotHeld,
            StorageError::LeaseExpired,
            StorageError::RetryBudgetExhausted,
            StorageError::ExternalTicketAlreadyLinked,
            StorageError::GroupNameTaken,
        ] {
            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["code"], "CONFLICT");
            assert_eq!(body["retryable"], false);
        }
    }

    #[tokio::test]
    async fn key_reuse_has_its_own_code() {
        let (status, body) = render(StorageError::IdempotencyKeyReused.into()).await;

        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "IDEMPOTENCY_KEY_REUSED");
    }

    #[tokio::test]
    async fn unexpected_failures_are_retryable_server_errors() {
        let (status, body) =
            render(StorageError::InvalidTaskState("unknown".to_owned()).into()).await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body["code"], "INTERNAL_ERROR");
        assert_eq!(body["retryable"], true);
    }
}
