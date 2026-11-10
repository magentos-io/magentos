//! Error types returned by command handlers.

use reqwest::StatusCode;
use thiserror::Error;

/// Errors surfaced by the Magentos CLI.
#[derive(Debug, Error)]
pub enum CliError {
    /// A command argument failed shared contract validation.
    #[error(transparent)]
    Validation(#[from] magentos_contracts::ValidationError),
    /// Reading credential material from standard input failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// HTTP client or response decoding failure.
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    /// Invalid configured or derived API URL.
    #[error(transparent)]
    Url(#[from] url::ParseError),
    /// Provider configuration was not valid JSON.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// OAuth authorization did not complete successfully.
    #[error("OAuth authorization failed: {0}")]
    OAuth(String),
    /// The selected-user context could not be resolved.
    #[error("{0}")]
    Context(String),
    /// The configured API URL is not an http or https URL.
    #[error("the API URL must be an http or https URL; check MAGENTOS_API_URL or --api-url")]
    InvalidApiUrl,
    /// The configured bearer token cannot be sent in an HTTP header.
    #[error("the token contains characters that cannot be sent; check MAGENTOS_TOKEN or --token")]
    InvalidToken,
    /// A command needs a user and none was given or selected.
    #[error("no user selected; run `magentos users use <id>` or set MAGENTOS_USER_ID")]
    NoUserSelected,
    /// API returned a structured non-success response.
    #[error("API request failed with {status}: {body}")]
    Api { status: StatusCode, body: String },
    /// A typed call failed: the API refused it or could not be reached.
    #[error("API request failed: {0}")]
    Client(#[from] magentos_client::ApiError),
    /// The operator console could not start or stopped on an error.
    #[cfg(feature = "tui")]
    #[error(transparent)]
    Tui(#[from] magentos_tui::TuiError),
}

impl From<magentos_client::ClientError> for CliError {
    fn from(error: magentos_client::ClientError) -> Self {
        match error {
            magentos_client::ClientError::InvalidBaseUrl => Self::InvalidApiUrl,
            magentos_client::ClientError::InvalidToken => Self::InvalidToken,
            magentos_client::ClientError::Http(error) => Self::Http(error),
        }
    }
}
