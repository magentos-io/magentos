//! HTTP error translation for domain and storage failures.

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header::RETRY_AFTER},
    response::{IntoResponse, Response},
};
use magentos_domain::ConnectionProviderError;
use magentos_providers::{BranchCheckError, ProviderError, SecretStoreError};
use magentos_storage::StorageError;
use serde_json::json;
use thiserror::Error;

/// Application errors exposed through the stable JSON error envelope.
#[derive(Debug, Error)]
pub(crate) enum ApiError {
    /// Request input failed shared contract validation.
    #[error("{0}")]
    Validation(String),
    /// The request carries no valid bearer token.
    #[error("{0}")]
    Unauthenticated(String),
    /// The caller is authenticated but may not make this request.
    #[error("{0}")]
    Forbidden(String),
    /// The identity service could not check the bearer token.
    #[error("the identity service is unavailable; retry shortly")]
    IdentityUnavailable,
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
    /// An external issue tracker call failed.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// The Git host does not hold the result an agent proposed.
    #[error(transparent)]
    Branch(#[from] BranchCheckError),
    /// The deployment has no secret store, so it offers no secrets.
    #[error("this deployment has no secret store; see docs/SECRETS.md")]
    SecretsDisabled,
    /// The deployment runs no analytics service.
    #[error("this deployment runs no analytics service; see docs/ANALYTICS.md")]
    AnalyticsDisabled,
    /// The analytics service could not be reached.
    #[error("the analytics service is unavailable")]
    AnalyticsUnavailable,
    /// The vault holding secret values failed.
    #[error(transparent)]
    SecretStore(#[from] SecretStoreError),
}

impl ApiError {
    /// Converts validation errors without coupling routes to a specific error type.
    pub(crate) fn validation(error: impl std::fmt::Display) -> Self {
        Self::Validation(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        // The client is told only that the provider was unreachable, so the cause
        // (refused connection, DNS, TLS, proxy) would otherwise be lost. The
        // transport strips the URL from this error, so logging it leaks nothing.
        if let Self::Provider(error @ ProviderError::Network(_)) = &self {
            tracing::warn!(?error, "a provider call failed before a response arrived");
        }
        // An operator must see why the vault failed; its errors hold no value.
        if let Self::SecretStore(error) = &self {
            tracing::warn!(%error, "a secret store call failed");
        }
        let mut retry_after = None;
        let (status, code) = match &self {
            Self::Provider(error) => match error {
                ProviderError::NotFound => (StatusCode::NOT_FOUND, "NOT_FOUND"),
                ProviderError::InvalidRequest(_) | ProviderError::InvalidBaseUrl(_) => {
                    (StatusCode::BAD_REQUEST, "VALIDATION_FAILED")
                }
                ProviderError::Unsupported(_) => {
                    (StatusCode::UNPROCESSABLE_ENTITY, "UNSUPPORTED_OPERATION")
                }
                ProviderError::RateLimited { retry_after: wait } => {
                    retry_after = wait.map(|wait| wait.as_secs().max(1));
                    (StatusCode::SERVICE_UNAVAILABLE, "PROVIDER_RATE_LIMITED")
                }
                ProviderError::Unauthorized
                | ProviderError::Forbidden
                | ProviderError::Upstream(_)
                | ProviderError::Network(_) => (StatusCode::BAD_GATEWAY, "PROVIDER_ERROR"),
            },
            Self::SecretsDisabled => (StatusCode::NOT_FOUND, "SECRETS_DISABLED"),
            Self::AnalyticsDisabled => (StatusCode::NOT_FOUND, "ANALYTICS_DISABLED"),
            Self::AnalyticsUnavailable => {
                retry_after = Some(1);
                (StatusCode::SERVICE_UNAVAILABLE, "ANALYTICS_UNAVAILABLE")
            }
            Self::SecretStore(SecretStoreError::Unavailable(_)) => {
                retry_after = Some(1);
                (StatusCode::SERVICE_UNAVAILABLE, "SECRET_STORE_UNAVAILABLE")
            }
            Self::SecretStore(SecretStoreError::Denied(_) | SecretStoreError::Upstream(_)) => {
                (StatusCode::BAD_GATEWAY, "SECRET_STORE_ERROR")
            }
            // The request is well formed; the repository is not in the state it claims.
            Self::Branch(_) => (StatusCode::CONFLICT, "CONFLICT"),
            Self::Unauthenticated(_) => (StatusCode::UNAUTHORIZED, "UNAUTHENTICATED"),
            Self::Forbidden(_)
            | Self::Storage(
                StorageError::RunnerHostOwnedElsewhere
                | StorageError::NotOnRunnerHost
                | StorageError::RunnerHostKeyChanged
                | StorageError::SplitForbidden(_)
                | StorageError::AccessForbidden(_),
            ) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
            Self::IdentityUnavailable => {
                retry_after = Some(1);
                (StatusCode::SERVICE_UNAVAILABLE, "IDENTITY_UNAVAILABLE")
            }
            Self::Validation(_)
            | Self::ConnectionProvider(_)
            | Self::OAuthConfiguration(_)
            | Self::Storage(
                StorageError::InvalidLeaseDuration
                | StorageError::OAuthAuthorizationInvalid
                | StorageError::AgentNotAssignable
                | StorageError::InvalidChange(_)
                | StorageError::DocumentRefused(_)
                | StorageError::InvalidRequest(_),
            ) => (StatusCode::BAD_REQUEST, "VALIDATION_FAILED"),
            Self::Storage(
                StorageError::DocumentNotFound
                | StorageError::TaskNotFound
                | StorageError::UserNotFound
                | StorageError::OrganizationNotFound
                | StorageError::ProjectNotFound
                | StorageError::RunnerHostNotFound
                | StorageError::RepositoryNotFound
                | StorageError::ConnectionNotFound
                | StorageError::GroupNotFound
                | StorageError::GroupMemberNotFound
                | StorageError::TagNotFound
                | StorageError::SecretNotFound
                | StorageError::EnvironmentNotFound
                | StorageError::EnvironmentChangeNotFound
                | StorageError::SyncLinkNotFound
                | StorageError::EnvironmentRevisionNotFound
                | StorageError::VariableNotFound
                | StorageError::SkillNotFound
                | StorageError::InstructionNotFound
                | StorageError::ChangeLogEntryNotFound
                | StorageError::ChangeNotFound
                | StorageError::AgentNotFound
                | StorageError::AgentTokenNotFound
                | StorageError::DeliveryNotFound
                | StorageError::DependencyNotFound
                | StorageError::GrantNotFound
                | StorageError::KitImageNotFound
                | StorageError::AccessRequestNotFound
                | StorageError::ProposalNotFound
                | StorageError::RoleNotFound
                | StorageError::RoleBindingNotFound,
            ) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
            Self::Storage(StorageError::StaleLeaseEpoch) => (StatusCode::CONFLICT, "STALE_LEASE"),
            Self::Storage(StorageError::InstructionLocked { .. }) => {
                (StatusCode::CONFLICT, "INSTRUCTION_LOCKED")
            }
            Self::Storage(StorageError::InstructionNameTakenAtScope { .. }) => {
                (StatusCode::CONFLICT, "INSTRUCTION_NAME_TAKEN")
            }
            Self::Storage(StorageError::InstructionsTooLarge(_)) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "INSTRUCTIONS_TOO_LARGE")
            }
            Self::Storage(
                StorageError::TaskAlreadyClaimed
                | StorageError::TaskNotClaimable
                | StorageError::TaskAssignedElsewhere
                | StorageError::VerificationNotMatched
                | StorageError::ConnectionNotUsable
                | StorageError::ConnectionNotActive
                | StorageError::LeaseNotHeld
                | StorageError::LeaseExpired
                | StorageError::LeaseEnded
                | StorageError::RetryBudgetExhausted
                | StorageError::ExternalTicketAlreadyLinked
                | StorageError::GroupNameTaken
                | StorageError::NameTaken
                | StorageError::GroupCycle
                | StorageError::MoveBlocked(_)
                | StorageError::MoveDetaches(_)
                | StorageError::ResourceHasDependents
                | StorageError::TaskNotProposable
                | StorageError::ChangeAlreadyProposed
                | StorageError::TaskHasOpenChange
                | StorageError::ChangeNotOpen
                | StorageError::TaskNotRequeueable
                | StorageError::TaskWaitsOnDependencies
                | StorageError::DependencyCycle
                | StorageError::DependencyAcrossProjects
                | StorageError::AgentNameTaken
                | StorageError::AgentDisabled
                | StorageError::NotADiscussion
                | StorageError::DiscussionTakesNoChange
                | StorageError::AccessConflict(_)
                | StorageError::ProposalNotPending
                | StorageError::EnvironmentChangeDecided
                | StorageError::RunnerHostHasNoKey
                | StorageError::RoleInUse
                | StorageError::RoleBindingExists
                | StorageError::DocumentConflict(_)
                | StorageError::DutyCannotClaim(_)
                | StorageError::SplitLimit(_)
                | StorageError::AgentNotOwned,
            ) => (StatusCode::CONFLICT, "CONFLICT"),
            Self::Storage(StorageError::IdempotencyKeyReused) => {
                (StatusCode::CONFLICT, "IDEMPOTENCY_KEY_REUSED")
            }
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR"),
        };
        // Rejected credentials need a person to reconnect the connection, so
        // retrying the same request cannot help.
        let retryable = status.is_server_error()
            && !matches!(
                self,
                Self::Provider(ProviderError::Unauthorized | ProviderError::Forbidden)
            );
        let body = Json(json!({
            "code": code,
            "message": self.to_string(),
            "retryable": retryable,
        }));
        let mut response = (status, body).into_response();
        if let Some(seconds) = retry_after {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};
    use magentos_domain::ConnectionProviderError;
    use magentos_providers::BranchCheckError;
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
    async fn authentication_failures_are_distinct_from_permission_failures() {
        let (status, body) = render(ApiError::Unauthenticated("no token".into())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["code"], "UNAUTHENTICATED");
        assert_eq!(body["retryable"], false);

        let (status, body) = render(ApiError::Forbidden("operator only".into())).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["code"], "FORBIDDEN");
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
            StorageError::SecretNotFound,
            StorageError::EnvironmentNotFound,
            StorageError::EnvironmentChangeNotFound,
            StorageError::SyncLinkNotFound,
            StorageError::EnvironmentRevisionNotFound,
            StorageError::VariableNotFound,
            StorageError::ChangeLogEntryNotFound,
            StorageError::ChangeNotFound,
            StorageError::AgentNotFound,
            StorageError::AgentTokenNotFound,
        ] {
            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(body["code"], "NOT_FOUND");
        }
    }

    #[tokio::test]
    async fn a_failing_secret_store_is_retryable_only_when_unavailable() {
        use magentos_providers::SecretStoreError;

        let (status, body) = render(SecretStoreError::Unavailable("sealed".into()).into()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "SECRET_STORE_UNAVAILABLE");
        assert_eq!(body["retryable"], true);

        let (status, body) = render(SecretStoreError::Denied("policy".into()).into()).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(body["code"], "SECRET_STORE_ERROR");

        let (status, body) = render(ApiError::SecretsDisabled).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "SECRETS_DISABLED");
        assert_eq!(body["retryable"], false);
    }

    #[tokio::test]
    async fn unusable_connections_conflict() {
        for error in [
            StorageError::ConnectionNotUsable,
            StorageError::ConnectionNotActive,
        ] {
            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["code"], "CONFLICT");
        }
    }

    #[tokio::test]
    async fn tracker_failures_map_to_distinct_statuses_and_codes() {
        use std::time::Duration;

        use magentos_providers::ProviderError;

        let cases = [
            (ProviderError::NotFound, 404, "NOT_FOUND", false),
            (
                ProviderError::InvalidRequest("bad".into()),
                400,
                "VALIDATION_FAILED",
                false,
            ),
            (
                ProviderError::Unsupported("nope".into()),
                422,
                "UNSUPPORTED_OPERATION",
                false,
            ),
            (ProviderError::Unauthorized, 502, "PROVIDER_ERROR", false),
            (ProviderError::Forbidden, 502, "PROVIDER_ERROR", false),
            (
                ProviderError::Upstream("status 500".into()),
                502,
                "PROVIDER_ERROR",
                true,
            ),
            (
                ProviderError::RateLimited {
                    retry_after: Some(Duration::from_secs(9)),
                },
                503,
                "PROVIDER_RATE_LIMITED",
                true,
            ),
        ];

        for (error, status, code, retryable) in cases {
            let label = format!("{error:?}");
            let (actual, body) = render(error.into()).await;

            assert_eq!(actual.as_u16(), status, "{label}");
            assert_eq!(body["code"], code, "{label}");
            assert_eq!(body["retryable"], retryable, "{label}");
        }
    }

    #[tokio::test]
    async fn rate_limits_advertise_when_to_retry() {
        use std::time::Duration;

        use magentos_providers::ProviderError;

        let response = ApiError::from(ProviderError::RateLimited {
            retry_after: Some(Duration::from_secs(9)),
        })
        .into_response();
        assert_eq!(response.headers()["retry-after"], "9");

        let response =
            ApiError::from(ProviderError::RateLimited { retry_after: None }).into_response();
        assert!(response.headers().get("retry-after").is_none());
    }

    #[tokio::test]
    async fn provider_errors_are_validation_failures() {
        let (status, body) = render(ConnectionProviderError::InvalidProviderKind.into()).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "VALIDATION_FAILED");
    }

    /// Each error is a `409 CONFLICT` that retrying cannot fix.
    async fn assert_conflicts(errors: impl IntoIterator<Item = StorageError>) {
        for error in errors {
            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["code"], "CONFLICT");
            assert_eq!(body["retryable"], false);
        }
    }

    #[tokio::test]
    async fn lease_conflicts_are_not_retryable() {
        assert_conflicts([
            StorageError::TaskAlreadyClaimed,
            StorageError::TaskNotClaimable,
            StorageError::TaskAssignedElsewhere,
        ])
        .await;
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
        assert_conflicts([
            StorageError::LeaseNotHeld,
            StorageError::LeaseExpired,
            StorageError::LeaseEnded,
            StorageError::RetryBudgetExhausted,
            StorageError::ExternalTicketAlreadyLinked,
            StorageError::GroupNameTaken,
            StorageError::NameTaken,
            StorageError::GroupCycle,
            StorageError::MoveBlocked("a task is leased".to_owned()),
            StorageError::MoveDetaches(2),
        ])
        .await;
    }

    #[tokio::test]
    async fn change_proposal_conflicts_are_not_retryable() {
        assert_conflicts([
            StorageError::TaskNotProposable,
            StorageError::ChangeAlreadyProposed,
            StorageError::TaskHasOpenChange,
        ])
        .await;
    }

    #[tokio::test]
    async fn a_branch_that_does_not_hold_the_result_conflicts() {
        for error in [
            BranchCheckError::HeadDiffers {
                actual: "c".repeat(40),
            },
            BranchCheckError::NoNewCommits,
            BranchCheckError::BaseNotAncestor,
        ] {
            let message = error.to_string();

            let (status, body) = render(error.into()).await;

            assert_eq!(status, StatusCode::CONFLICT, "{message}");
            assert_eq!(body["code"], "CONFLICT");
            assert_eq!(body["message"], message);
            assert_eq!(body["retryable"], false);
        }
    }

    #[tokio::test]
    async fn a_change_that_fails_validation_is_a_validation_failure() {
        let error = StorageError::InvalidChange(
            magentos_contracts::ValidationError::ChangeDoesNotAdvanceBase,
        );

        let (status, body) = render(error.into()).await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "VALIDATION_FAILED");
        assert_eq!(
            body["message"],
            "result_sha must differ from the task's base_sha"
        );
        assert_eq!(body["retryable"], false);
    }

    #[tokio::test]
    async fn instruction_refusals_have_their_own_codes() {
        let name = || "security".to_owned();
        for (error, status, code) in [
            (
                StorageError::InstructionLocked { name: name() },
                StatusCode::CONFLICT,
                "INSTRUCTION_LOCKED",
            ),
            (
                StorageError::InstructionNameTakenAtScope { name: name() },
                StatusCode::CONFLICT,
                "INSTRUCTION_NAME_TAKEN",
            ),
            (
                StorageError::InstructionsTooLarge(magentos_domain::instructions::TooLarge {
                    blocks: 40,
                    bytes: 1,
                }),
                StatusCode::UNPROCESSABLE_ENTITY,
                "INSTRUCTIONS_TOO_LARGE",
            ),
            (
                StorageError::InstructionNotFound,
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
            ),
        ] {
            let (got, body) = render(error.into()).await;
            assert_eq!(got, status);
            assert_eq!(body["code"], code);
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
