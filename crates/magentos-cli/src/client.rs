//! Shared HTTP client utilities for command handlers.

use reqwest::Response;
use url::Url;

use crate::{ApiVersion, error::CliError};

/// Thin client wrapper that centralizes API URL handling and response output.
pub(crate) struct ApiClient {
    base_url: Url,
    api_version: ApiVersion,
    http: reqwest::Client,
}

impl ApiClient {
    /// Creates a client for one Magentos API base URL.
    pub(crate) fn new(base_url: Url, api_version: ApiVersion) -> Self {
        Self {
            base_url,
            api_version,
            http: reqwest::Client::new(),
        }
    }

    /// Resolves an API path relative to the configured base URL.
    pub(crate) fn endpoint(&self, path: &str) -> Result<Url, CliError> {
        Ok(self.base_url.join(path)?)
    }

    /// Resolves a versioned API path relative to the configured base URL.
    pub(crate) fn versioned_endpoint(&self, path: &str) -> Result<Url, CliError> {
        self.endpoint(&format!("{}/{path}", self.api_version.path_prefix()))
    }

    /// Returns the shared HTTP client.
    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Prints a successful JSON response without presentation-specific changes.
    pub(crate) async fn print_response(&self, response: Response) -> Result<(), CliError> {
        let response = ensure_success(response).await?;
        println!("{}", response.text().await?);
        Ok(())
    }
}

/// Returns the caller's idempotency key, or a fresh one for a single attempt.
///
/// Pass `--idempotency-key` to retry a mutation whose outcome is uncertain.
pub(crate) fn idempotency_key(provided: Option<String>, prefix: &str) -> String {
    provided.unwrap_or_else(|| format!("{prefix}-{}", uuid::Uuid::new_v4()))
}

/// Converts non-success API responses into a typed CLI error.
pub(crate) async fn ensure_success(response: Response) -> Result<Response, CliError> {
    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let body = response.text().await?;
    Err(CliError::Api { status, body })
}

#[cfg(test)]
mod tests {
    use super::idempotency_key;

    #[test]
    fn keeps_a_caller_supplied_key() {
        assert_eq!(
            idempotency_key(Some("retry-1".to_owned()), "claim"),
            "retry-1"
        );
    }

    #[test]
    fn generates_a_prefixed_key_when_none_is_supplied() {
        let key = idempotency_key(None, "claim");

        assert!(key.starts_with("claim-"));
        assert!(uuid::Uuid::parse_str(&key["claim-".len()..]).is_ok());
    }

    #[test]
    fn generated_keys_are_unique_per_attempt() {
        assert_ne!(
            idempotency_key(None, "claim"),
            idempotency_key(None, "claim")
        );
    }
}
