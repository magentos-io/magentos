//! Settings of a shell server process, read from flags and the environment.
//!
//! The server holds no token: each session brings its caller's.

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use thiserror::Error;
use url::Url;

/// Address served when none is given: loopback only.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8083";
/// API used when none is given, as for the CLI.
pub const DEFAULT_API_URL: &str = "http://localhost:8080";
/// Program each session runs.
pub const DEFAULT_PROGRAM: &str = "/bin/bash";
/// Sessions served at once.
pub const DEFAULT_MAX_SESSIONS: usize = 16;
/// How long a session may go without input before it is closed.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Settings of one shell server.
#[derive(Clone, Debug)]
pub struct ShellConfig {
    /// API base URL, always ending in `/`. Sessions reach it under this URL too.
    pub api_url: Url,
    /// Where to listen.
    pub listen: SocketAddr,
    /// Sessions served at once; more are refused.
    pub max_sessions: usize,
    /// A session without input for this long is closed.
    pub idle_timeout: Duration,
    /// Browser origins, such as `https://magentos.example.com`, that may open
    /// a session. Empty means the origin must match the `Host` the browser
    /// asked for, as it does behind the console's own proxy.
    pub allowed_origins: Vec<String>,
    /// Program each session runs in its terminal.
    pub program: PathBuf,
}

/// Why the settings are not usable. Messages name settings, never values.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    /// The API URL does not parse or is not HTTP(S).
    #[error("MAGENTOS_API_URL must be an http or https URL")]
    InvalidApiUrl,
    /// The listen address does not parse.
    #[error("--listen must be a socket address, such as 0.0.0.0:8083")]
    InvalidListenAddress,
    /// Zero sessions would refuse everyone.
    #[error("MAGENTOS_SHELL_MAX_SESSIONS must be at least 1")]
    NoSessions,
}

impl ShellConfig {
    /// Builds the settings from raw values, as found in flags and environment.
    pub fn from_values(
        api_url: Option<&str>,
        listen: &str,
        max_sessions: usize,
        idle_timeout: Duration,
        allowed_origins: impl IntoIterator<Item = String>,
        program: PathBuf,
    ) -> Result<Self, ConfigError> {
        if max_sessions == 0 {
            return Err(ConfigError::NoSessions);
        }
        Ok(Self {
            api_url: parse_api_url(api_url)?,
            listen: listen
                .parse()
                .map_err(|_| ConfigError::InvalidListenAddress)?,
            max_sessions,
            idle_timeout,
            allowed_origins: allowed_origins
                .into_iter()
                .map(|origin| origin.trim().trim_end_matches('/').to_owned())
                .filter(|origin| !origin.is_empty())
                .collect(),
            program,
        })
    }
}

/// Parses the API base URL, or the default one when unset, so that relative
/// paths join under it.
fn parse_api_url(api_url: Option<&str>) -> Result<Url, ConfigError> {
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{ConfigError, DEFAULT_IDLE_TIMEOUT, DEFAULT_LISTEN, DEFAULT_PROGRAM, ShellConfig};

    fn config(
        api_url: Option<&str>,
        max_sessions: usize,
        origins: &[&str],
    ) -> Result<ShellConfig, ConfigError> {
        ShellConfig::from_values(
            api_url,
            DEFAULT_LISTEN,
            max_sessions,
            DEFAULT_IDLE_TIMEOUT,
            origins.iter().map(|origin| (*origin).to_owned()),
            PathBuf::from(DEFAULT_PROGRAM),
        )
    }

    #[test]
    fn keeps_a_path_prefix_and_trims_origins() {
        let config = config(
            Some("https://example.com/magentos"),
            4,
            &[" https://console.example.com/ ", ""],
        )
        .unwrap();

        assert_eq!(config.api_url.as_str(), "https://example.com/magentos/");
        assert_eq!(config.allowed_origins, ["https://console.example.com"]);
    }

    #[test]
    fn refuses_unusable_settings() {
        assert_eq!(
            config(Some("ftp://example.com"), 4, &[]).err(),
            Some(ConfigError::InvalidApiUrl)
        );
        assert_eq!(config(None, 0, &[]).err(), Some(ConfigError::NoSessions));
    }
}
