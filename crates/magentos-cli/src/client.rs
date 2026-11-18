//! Shared HTTP client utilities for command handlers.

use magentos_ops::Operation;
use reqwest::Response;
use url::Url;
use uuid::Uuid;

pub(crate) use magentos_client::{derived_key, idempotency_key, parse_lifetime};

use crate::{ApiVersion, error::CliError};

/// Thin wrapper around the shared API client that adds the selected user and
/// response output.
pub(crate) struct ApiClient {
    api: magentos_client::ApiClient,
    api_version: ApiVersion,
    selected_user: Option<Uuid>,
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
        let mut builder = magentos_client::ApiClient::builder(base_url)
            .user_agent(concat!("magentos-cli/", env!("CARGO_PKG_VERSION")));
        if let Some(token) = token {
            builder = builder.token(token);
        }
        if let Some(user_id) = selected_user {
            builder = builder.acting_user(user_id);
        }
        Ok(Self {
            api: builder.build()?,
            api_version,
            selected_user,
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
        Ok(self.api.endpoint(path)?)
    }

    /// Resolves a versioned API path relative to the configured base URL.
    pub(crate) fn versioned_endpoint(&self, path: &str) -> Result<Url, CliError> {
        self.endpoint(&format!("{}/{path}", self.api_version.path_prefix()))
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
    use uuid::Uuid;

    use super::ApiClient;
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
    fn an_api_url_that_is_not_http_is_refused() {
        let url = Url::parse("mailto:ops@example.com").unwrap();

        assert!(matches!(
            ApiClient::new(url, ApiVersion::V1, None, None),
            Err(CliError::InvalidApiUrl)
        ));
    }
}
