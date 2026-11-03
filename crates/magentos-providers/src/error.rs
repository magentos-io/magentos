//! Failures raised while talking to an issue tracker.

use std::time::Duration;

use magentos_domain::ConnectionProviderError;
use thiserror::Error;

/// A failed tracker operation, classified so callers can react without
/// inspecting provider-specific responses.
#[derive(Debug, Error)]
pub enum ProviderError {
    /// The provider rejected the connection's credentials.
    #[error("the provider rejected the connection credentials")]
    Unauthorized,
    /// The credentials are valid but may not touch the requested resource.
    #[error("the provider denied access to the requested resource")]
    Forbidden,
    /// The requested repository, project, or issue does not exist.
    #[error("the requested resource was not found at the provider")]
    NotFound,
    /// The provider throttled the request.
    #[error("the provider rate limit was reached")]
    RateLimited {
        /// How long the provider asked the caller to wait, when known.
        retry_after: Option<Duration>,
    },
    /// The request cannot be expressed to the provider.
    #[error("{0}")]
    InvalidRequest(String),
    /// The provider or the connection does not support the operation.
    #[error("{0}")]
    Unsupported(String),
    /// The provider answered with something the adapter cannot interpret.
    #[error("the provider returned an unexpected response: {0}")]
    Upstream(String),
    /// The provider could not be reached.
    #[error("the provider could not be reached")]
    Network(#[source] reqwest::Error),
    /// The connection's `base_url` is not allowed.
    #[error("connection base_url is not allowed: {0}")]
    InvalidBaseUrl(#[from] ConnectionProviderError),
}
