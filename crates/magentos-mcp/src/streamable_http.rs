//! The Streamable HTTP transport: the same eight tools for harnesses and remote
//! sandboxes that cannot start a local process.
//!
//! One server process serves many agents, so identity cannot come from the
//! environment as on stdio. Each request carries its agent token in
//! `Authorization: Bearer mag_...`, and every tool call reaches the API under
//! the token of the request that made it. The server keeps no session: there is
//! no session ID to steal or confuse, and no tool ever takes a token argument.
//!
//! The server only checks that the credential is shaped like an agent token
//! (never the operator token). The API decides whether it is valid, for the
//! project it belongs to, on every call.
//!
//! TLS ends at the ingress in front of this server; it speaks plain HTTP and
//! listens on loopback unless told otherwise.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Json, Router,
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use magentos_client::ApiClient;
use magentos_contracts::AGENT_TOKEN_MARKER;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use serde_json::json;
use thiserror::Error;
use url::Url;

use crate::{
    config::{ConfigError, api_client, parse_api_url},
    tools::MagentosTools,
};

/// Address served when `--listen` is not given: loopback only.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8090";
/// Path of the MCP endpoint.
pub const MCP_PATH: &str = "/mcp";
/// Path of the health check, which needs no token and calls nothing.
pub const HEALTH_PATH: &str = "/healthz";
/// Longest credential accepted; agent tokens are far shorter.
const MAX_TOKEN_LENGTH: usize = 512;

/// Settings of an HTTP server process. Unlike stdio, it holds no token.
#[derive(Debug)]
pub struct HttpConfig {
    /// API base URL, always ending in `/`.
    pub api_url: Url,
    /// Where to listen.
    pub listen: SocketAddr,
    /// `Host` values served besides loopback, such as `mcp.example.com`.
    ///
    /// A request for any other host is refused, which keeps a browser on a
    /// hostile page from reaching a server bound to a private address.
    pub allowed_hosts: Vec<String>,
}

impl HttpConfig {
    /// Builds the settings from raw values, as found in flags and environment.
    pub fn from_values(
        api_url: Option<&str>,
        listen: &str,
        allowed_hosts: impl IntoIterator<Item = String>,
    ) -> Result<Self, HttpConfigError> {
        Ok(Self {
            api_url: parse_api_url(api_url)?,
            listen: listen
                .parse()
                .map_err(|_| HttpConfigError::InvalidListenAddress)?,
            allowed_hosts: allowed_hosts
                .into_iter()
                .map(|host| host.trim().to_owned())
                .filter(|host| !host.is_empty())
                .collect(),
        })
    }
}

/// Why the settings do not describe a usable HTTP server.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum HttpConfigError {
    /// The API URL is not usable.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// The listen address is not `host:port` with an IP address.
    #[error("--listen must be an address such as {DEFAULT_LISTEN}")]
    InvalidListenAddress,
}

/// The agent token of a request, checked for shape by [`require_agent_token`].
///
/// It is the only place a token lives on this transport, and it never prints.
#[derive(Clone)]
pub struct AgentToken(String);

impl AgentToken {
    /// The token, to send to the API as the request's identity.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for AgentToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AgentToken(..)")
    }
}

/// Why a request is refused before it reaches any tool.
#[derive(Debug, Error, PartialEq, Eq)]
enum TokenProblem {
    #[error("send your agent token as `Authorization: Bearer {AGENT_TOKEN_MARKER}...`")]
    Missing,
    #[error(
        "the credential must be an agent token ({AGENT_TOKEN_MARKER}...); \
         the MCP server never accepts any other kind"
    )]
    NotAnAgentToken,
}

/// Reads the agent token from `Authorization: Bearer <token>`.
fn bearer_token(headers: &HeaderMap) -> Result<AgentToken, TokenProblem> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(TokenProblem::Missing)?;
    let (scheme, token) = value.split_once(' ').ok_or(TokenProblem::Missing)?;
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() {
        return Err(TokenProblem::Missing);
    }
    if !token.starts_with(AGENT_TOKEN_MARKER)
        || token.len() > MAX_TOKEN_LENGTH
        || !token.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(TokenProblem::NotAnAgentToken);
    }
    Ok(AgentToken(token.to_owned()))
}

/// Refuses a request without an agent token, in the API's error envelope, and
/// hands the token to the tools through the request's extensions.
async fn require_agent_token(mut request: Request, next: Next) -> Response {
    match bearer_token(request.headers()) {
        Ok(token) => {
            request.extensions_mut().insert(token);
            next.run(request).await
        }
        Err(problem) => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"))],
            Json(json!({
                "code": "UNAUTHENTICATED",
                "message": problem.to_string(),
                "retryable": false,
            })),
        )
            .into_response(),
    }
}

/// The HTTP application: the MCP endpoint behind the token check, and a health
/// check beside it. `api` carries no token of its own.
pub fn router(api: ApiClient, allowed_hosts: &[String]) -> Router {
    let mut hosts: Vec<String> = ["localhost", "127.0.0.1", "::1"]
        .map(String::from)
        .into_iter()
        .collect();
    hosts.extend(allowed_hosts.iter().cloned());
    // No sessions: each request stands alone under its own token, and replies
    // in plain JSON, which every client reads and no proxy buffers.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_allowed_hosts(hosts);
    let service = StreamableHttpService::new(
        move || Ok(MagentosTools::per_request(api.clone())),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    let mcp = Router::new()
        .route_service("/", service)
        .layer(middleware::from_fn(require_agent_token));
    Router::new()
        .route(HEALTH_PATH, get(|| async { StatusCode::NO_CONTENT }))
        .nest(MCP_PATH, mcp)
}

/// Serves the tools over Streamable HTTP until `shutdown` completes.
pub async fn serve_http(
    config: HttpConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let api = api_client(&config.api_url, None)?;
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    tracing::info!(
        api = %config.api_url,
        "Magentos MCP server listening on {}{MCP_PATH}",
        listener.local_addr()?,
    );
    axum::serve(listener, router(api, &config.allowed_hosts))
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn reads_an_agent_token_from_a_bearer_header() {
        for value in ["Bearer mag_0123", "bearer  mag_0123 ", "BEARER mag_0123"] {
            let token = bearer_token(&headers(value)).unwrap();
            assert_eq!(token.expose(), "mag_0123", "{value}");
        }
    }

    #[test]
    fn a_missing_or_malformed_header_asks_for_an_agent_token() {
        let mut none = HeaderMap::new();
        assert_eq!(bearer_token(&none).err(), Some(TokenProblem::Missing));
        none.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer"));
        assert_eq!(bearer_token(&none).err(), Some(TokenProblem::Missing));
        for value in ["Bearer ", "Basic mag_0123", "mag_0123"] {
            assert_eq!(
                bearer_token(&headers(value)).err(),
                Some(TokenProblem::Missing),
                "{value}"
            );
        }
    }

    #[test]
    fn anything_but_an_agent_token_is_refused_without_being_echoed() {
        let operator = "operator-token-0123456789abcdef";
        let error = bearer_token(&headers(&format!("Bearer {operator}")))
            .err()
            .unwrap();

        assert_eq!(error, TokenProblem::NotAnAgentToken);
        assert!(!error.to_string().contains(operator));
        let long = format!("Bearer mag_{}", "a".repeat(MAX_TOKEN_LENGTH));
        assert_eq!(
            bearer_token(&headers(&long)).err(),
            Some(TokenProblem::NotAnAgentToken)
        );
    }

    #[test]
    fn a_token_never_prints() {
        let token = bearer_token(&headers("Bearer mag_secret")).unwrap();

        assert!(!format!("{token:?}").contains("secret"));
    }

    #[test]
    fn settings_need_an_ip_address_to_listen_on() {
        let config = HttpConfig::from_values(
            Some("http://api:8080"),
            DEFAULT_LISTEN,
            ["mcp.example.com".to_owned(), " ".to_owned()],
        )
        .unwrap();
        assert_eq!(config.listen.to_string(), DEFAULT_LISTEN);
        assert_eq!(config.allowed_hosts, ["mcp.example.com"]);

        assert_eq!(
            HttpConfig::from_values(None, "localhost:8090", []).err(),
            Some(HttpConfigError::InvalidListenAddress)
        );
        assert_eq!(
            HttpConfig::from_values(Some("ftp://api"), DEFAULT_LISTEN, []).err(),
            Some(HttpConfigError::Config(ConfigError::InvalidApiUrl))
        );
    }
}
