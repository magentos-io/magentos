//! Shared HTTP client utilities for command handlers.

use std::sync::Arc;

use magentos_client::session::Session;
use magentos_ops::Operation;
use reqwest::Response;
use url::Url;

pub(crate) use magentos_client::{derived_key, idempotency_key, parse_lifetime};

use crate::{ApiVersion, error::CliError};

/// Thin wrapper around the shared API client that adds response output.
pub(crate) struct ApiClient {
    api: magentos_client::ApiClient,
    api_version: ApiVersion,
}

impl ApiClient {
    /// Creates a client for one Magentos API base URL that sends `token` as a
    /// bearer token. Who acts is the token's holder: no request names a user.
    ///
    /// The token is trimmed, because shells add line breaks to piped and
    /// pasted values.
    ///
    /// With a `session`, the typed calls refresh its access tokens as they
    /// expire, and `token` is its current one for raw requests.
    pub(crate) fn new(
        base_url: Url,
        api_version: ApiVersion,
        token: Option<String>,
        session: Option<Arc<Session>>,
    ) -> Result<Self, CliError> {
        let mut builder = magentos_client::ApiClient::builder(base_url)
            .user_agent(concat!("magentos-cli/", env!("CARGO_PKG_VERSION")));
        if let Some(token) = token {
            builder = builder.token(token);
        }
        if let Some(session) = session {
            builder = builder.session(session);
        }
        Ok(Self {
            api: builder.build()?,
            api_version,
        })
    }

    /// Resolves an API path relative to the configured base URL.
    pub(crate) fn endpoint(&self, path: &str) -> Result<Url, CliError> {
        Ok(self.api.endpoint(path)?)
    }

    /// Resolves a versioned API path relative to the configured base URL.
    pub(crate) fn versioned_endpoint(&self, path: &str) -> Result<Url, CliError> {
        self.endpoint(&format!("{}/{path}", self.api_version.path_prefix()))
    }

    /// Resolves a path of the identity service, which the API forwards under
    /// `/identity`.
    pub(crate) fn identity_endpoint(&self, path: &str) -> Result<Url, CliError> {
        self.endpoint(&format!(
            "identity/{}/{path}",
            self.api_version.path_prefix()
        ))
    }

    /// Returns the shared HTTP client.
    pub(crate) fn http(&self) -> &reqwest::Client {
        self.api.http()
    }

    /// Returns the typed API client.
    pub(crate) fn api(&self) -> &magentos_client::ApiClient {
        &self.api
    }

    /// Runs an operation of the shared catalog under the caller's key, or a
    /// fresh one, and prints the API's answer as JSON.
    pub(crate) async fn run_operation(
        &self,
        operation: Operation,
        key: Option<String>,
    ) -> Result<(), CliError> {
        let key = key.unwrap_or_else(|| operation.new_key("cli"));
        let answer = operation.run(&self.api, &key).await?;
        println!("{answer}");
        Ok(())
    }

    /// Prints a successful JSON response without presentation-specific changes.
    pub(crate) async fn print_response(&self, response: Response) -> Result<(), CliError> {
        let response = ensure_success(response).await?;
        println!("{}", response.text().await?);
        Ok(())
    }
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

    use super::ApiClient;
    use crate::{ApiVersion, error::CliError};

    #[test]
    fn a_token_with_a_line_break_is_trimmed_and_a_control_character_refused() {
        let url = Url::parse("http://localhost:8080").unwrap();

        assert!(ApiClient::new(url.clone(), ApiVersion::V1, Some("tok\r\n".into()), None).is_ok());
        assert!(matches!(
            ApiClient::new(url, ApiVersion::V1, Some("to\u{7}k".into()), None),
            Err(CliError::InvalidToken)
        ));
    }

    #[test]
    fn an_api_url_that_is_not_http_is_refused() {
        let url = Url::parse("mailto:ops@example.com").unwrap();

        assert!(matches!(
            ApiClient::new(url, ApiVersion::V1, None, None),
            Err(CliError::InvalidApiUrl)
        ));
    }
}
