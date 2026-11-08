//! Shared HTTP client utilities for command handlers.

use magentos_contracts::{ACTOR_HEADER, AGENT_TOKEN_MARKER};
use reqwest::{
    Response,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
};
use url::Url;
use uuid::Uuid;

use crate::{ApiVersion, error::CliError};

/// Thin client wrapper that centralizes API URL handling and response output.
pub(crate) struct ApiClient {
    base_url: Url,
    api_version: ApiVersion,
    selected_user: Option<Uuid>,
    http: reqwest::Client,
}

impl ApiClient {
    /// Creates a client for one Magentos API base URL that sends `token` as a
    /// bearer token and, for the operator, labels every request with the
    /// selected user.
    ///
    /// The token is trimmed, because shells add line breaks to piped and
    /// pasted values. An agent token never carries the user label: the API
    /// refuses it from agents, which act as themselves.
    pub(crate) fn new(
        base_url: Url,
        api_version: ApiVersion,
        selected_user: Option<Uuid>,
        token: Option<String>,
    ) -> Result<Self, CliError> {
        let mut headers = HeaderMap::new();
        let token = token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty());
        let is_agent = token.is_some_and(|token| token.starts_with(AGENT_TOKEN_MARKER));
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| CliError::InvalidToken)?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        if let Some(user_id) = selected_user.filter(|_| !is_agent) {
            let value = HeaderValue::from_str(&user_id.to_string())
                .expect("a UUID is a valid header value");
            headers.insert(ACTOR_HEADER, value);
        }
        Ok(Self {
            base_url,
            api_version,
            selected_user,
            http: reqwest::Client::builder()
                .default_headers(headers)
                .build()?,
        })
    }

    /// Returns the explicit user, falling back to the selected one.
    pub(crate) fn require_user(&self, explicit: Option<Uuid>) -> Result<Uuid, CliError> {
        explicit
            .or(self.selected_user)
            .ok_or(CliError::NoUserSelected)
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
    use url::Url;
    use uuid::Uuid;

    use super::{ApiClient, idempotency_key};
    use crate::{ApiVersion, error::CliError};

    fn client(selected_user: Option<Uuid>) -> ApiClient {
        let url = Url::parse("http://localhost:8080").unwrap();
        ApiClient::new(url, ApiVersion::V1, selected_user, None).unwrap()
    }

    #[test]
    fn an_explicit_user_wins_over_the_selected_one() {
        let selected = Uuid::new_v4();
        let explicit = Uuid::new_v4();

        assert_eq!(
            client(Some(selected)).require_user(Some(explicit)).unwrap(),
            explicit
        );
        assert_eq!(client(Some(selected)).require_user(None).unwrap(), selected);
    }

    #[test]
    fn a_user_is_required_when_none_is_selected() {
        assert!(matches!(
            client(None).require_user(None),
            Err(CliError::NoUserSelected)
        ));
    }

    #[test]
    fn a_token_with_a_line_break_is_trimmed_and_a_control_character_refused() {
        let url = Url::parse("http://localhost:8080").unwrap();

        assert!(ApiClient::new(url.clone(), ApiVersion::V1, None, Some("tok\r\n".into())).is_ok());
        assert!(matches!(
            ApiClient::new(url, ApiVersion::V1, None, Some("to\u{7}k".into())),
            Err(CliError::InvalidToken)
        ));
    }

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
