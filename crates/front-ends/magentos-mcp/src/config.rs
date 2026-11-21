//! Configuration, read only from the environment.
//!
//! The token never travels as a tool argument: an agent cannot choose whose
//! identity it acts under, and the token never enters the model's context.

use std::time::Duration;

use magentos_client::{ApiClient, ClientError};
use magentos_contracts::AGENT_TOKEN_MARKER;
use thiserror::Error;
use url::Url;

/// Variable holding the Magentos API base URL.
pub const API_URL_VARIABLE: &str = "MAGENTOS_API_URL";
/// Variable holding the agent token.
pub const TOKEN_VARIABLE: &str = "MAGENTOS_TOKEN";
/// API used when [`API_URL_VARIABLE`] is unset, as for the CLI.
pub const DEFAULT_API_URL: &str = "http://localhost:8080";
/// How long one API call may take before its outcome counts as unknown.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Settings of one MCP server process.
pub struct Config {
    /// API base URL, always ending in `/` so relative paths join under it.
    pub api_url: Url,
    /// Agent token sent as the bearer token.
    pub token: String,
}

/// Why the environment does not describe a usable server.
///
/// Messages name variables, never their values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    /// The token variable is unset or blank.
    #[error("{TOKEN_VARIABLE} must be set to an agent token ({AGENT_TOKEN_MARKER}...)")]
    MissingToken,
    /// The token is not an agent token, such as the operator token.
    #[error(
        "{TOKEN_VARIABLE} must be an agent token ({AGENT_TOKEN_MARKER}...); \
         the MCP server never runs with the operator token"
    )]
    NotAnAgentToken,
    /// The API URL does not parse or is not HTTP(S).
    #[error("{API_URL_VARIABLE} must be an http or https URL")]
    InvalidApiUrl,
}

impl Config {
    /// Reads the configuration from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_values(
            std::env::var(API_URL_VARIABLE).ok().as_deref(),
            std::env::var(TOKEN_VARIABLE).ok().as_deref(),
        )
    }

    /// Builds the configuration from raw values, as found in the environment.
    ///
    /// The token is trimmed, because shells and config files add line breaks.
    pub fn from_values(api_url: Option<&str>, token: Option<&str>) -> Result<Self, ConfigError> {
        let token = token
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or(ConfigError::MissingToken)?;
        if !token.starts_with(AGENT_TOKEN_MARKER) {
            return Err(ConfigError::NotAnAgentToken);
        }

        let api_url = parse_api_url(api_url)?;

        Ok(Self {
            api_url,
            token: token.to_owned(),
        })
    }

    /// Builds a client that sends the agent token on every request.
    pub fn api_client(&self) -> Result<ApiClient, ClientError> {
        api_client(&self.api_url, Some(&self.token))
    }
}

/// Parses the API base URL, or the default one when unset, so that relative
/// paths join under it.
pub fn parse_api_url(api_url: Option<&str>) -> Result<Url, ConfigError> {
    let api_url = api_url
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .unwrap_or(DEFAULT_API_URL);
    let mut api_url = Url::parse(api_url).map_err(|_| ConfigError::InvalidApiUrl)?;
    if !matches!(api_url.scheme(), "http" | "https") || api_url.cannot_be_a_base() {
        return Err(ConfigError::InvalidApiUrl);
    }
    if !api_url.path().ends_with('/') {
        let path = format!("{}/", api_url.path());
        api_url.set_path(&path);
    }
    Ok(api_url)
}

/// Builds the client every tool calls the API through. Without a `token` it
/// sends none, for a server that picks the token of each request.
pub fn api_client(api_url: &Url, token: Option<&str>) -> Result<ApiClient, ClientError> {
    let mut builder = ApiClient::builder(api_url.clone())
        .user_agent(concat!("magentos-mcp/", env!("CARGO_PKG_VERSION")))
        .timeout(REQUEST_TIMEOUT);
    if let Some(token) = token {
        builder = builder.token(token);
    }
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::{Config, ConfigError, DEFAULT_API_URL};

    const TOKEN: &str = "mag_0123456789abcdef";

    #[test]
    fn reads_an_agent_token_and_the_default_api() {
        let config = Config::from_values(None, Some(&format!("  {TOKEN}\n"))).unwrap();

        assert_eq!(config.token, TOKEN);
        assert_eq!(config.api_url.as_str(), format!("{DEFAULT_API_URL}/"));
    }

    #[test]
    fn keeps_a_path_prefix_so_versioned_paths_join_under_it() {
        let config =
            Config::from_values(Some("https://example.com/magentos"), Some(TOKEN)).unwrap();

        assert_eq!(
            config.api_url.join("v1/tasks").unwrap().as_str(),
            "https://example.com/magentos/v1/tasks"
        );
    }

    #[test]
    fn requires_a_token() {
        for token in [None, Some(""), Some("  \n")] {
            assert_eq!(
                Config::from_values(None, token).err(),
                Some(ConfigError::MissingToken)
            );
        }
    }

    #[test]
    fn refuses_anything_but_an_agent_token() {
        let error = Config::from_values(None, Some("operator-token-0123456789abcdef"))
            .err()
            .unwrap();

        assert_eq!(error, ConfigError::NotAnAgentToken);
        assert!(!error.to_string().contains("operator-token"));
    }

    #[test]
    fn refuses_an_api_url_that_is_not_http() {
        for url in ["not a url", "ftp://example.com", "mailto:ops@example.com"] {
            assert_eq!(
                Config::from_values(Some(url), Some(TOKEN)).err(),
                Some(ConfigError::InvalidApiUrl),
                "{url}"
            );
        }
    }
}
