//! Error types returned by command handlers.

use reqwest::StatusCode;
use thiserror::Error;

/// Errors surfaced by the Magentos CLI.
#[derive(Debug, Error)]
pub enum CliError {
    /// Reading credential material from standard input failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// HTTP client or response decoding failure.
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    /// Invalid configured or derived API URL.
    #[error(transparent)]
    Url(#[from] url::ParseError),
    /// API returned a structured non-success response.
    #[error("API request failed with {status}: {body}")]
    Api { status: StatusCode, body: String },
}
