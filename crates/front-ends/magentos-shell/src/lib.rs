//! The web shell: a terminal in the browser console, running the Magentos
//! command line in this server's container.
//!
//! Each WebSocket on [`SHELL_PATH`] gets its own program, `bash` by default, in
//! its own terminal and home directory, with `MAGENTOS_API_URL` and the
//! caller's `MAGENTOS_TOKEN` set. The server holds no credentials: the browser
//! sends its token in the first message, and the API decides through
//! `GET /v1/me` whether that token may use the shell (see [`authorize`]).
//! Rules stay in the API; this is a transport.
//!
//! The protocol is in `magentos_contracts::shell`.

pub mod authorize;
pub mod config;
mod pty;
mod session;

use std::sync::Arc;

use axum::{
    Router,
    extract::{State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
pub use config::{ConfigError, ShellConfig};
use magentos_contracts::SHELL_PROTOCOL;
use tokio::sync::Semaphore;
use tracing_subscriber::EnvFilter;

/// Path of the WebSocket endpoint, under the console's origin.
pub const SHELL_PATH: &str = "/shell/ws";
/// Path of the health check, which needs no token and calls nothing.
pub const HEALTH_PATH: &str = "/healthz";
/// Largest frame a browser may send: keystrokes and pastes, not files.
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// Log filter used when `RUST_LOG` is unset.
const DEFAULT_LOG_FILTER: &str = "magentos_shell=info";

#[derive(Clone)]
struct AppState {
    config: Arc<ShellConfig>,
    sessions: Arc<Semaphore>,
}

/// Sends logs to standard error, filtered by `RUST_LOG`.
pub fn init_logging() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| DEFAULT_LOG_FILTER.into()),
        )
        .init();
}

/// The shell's routes.
pub fn router(config: ShellConfig) -> Router {
    let state = AppState {
        sessions: Arc::new(Semaphore::new(config.max_sessions)),
        config: Arc::new(config),
    };
    Router::new()
        .route(SHELL_PATH, get(open_session))
        .route(HEALTH_PATH, get(|| async { "ok" }))
        .with_state(state)
}

/// Serves the shell until `shutdown` completes.
pub async fn serve(
    config: ShellConfig,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let listen = config.listen;
    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!(%listen, api = %config.api_url, "Magentos shell listening");
    axum::serve(listener, router(config))
        .with_graceful_shutdown(shutdown)
        .await
}

async fn open_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !origin_allowed(&headers, &state.config.allowed_origins) {
        tracing::warn!("refused a shell connection from another origin");
        return (StatusCode::FORBIDDEN, "origin not allowed\n").into_response();
    }
    // Taken before the upgrade so that a full shell says so on the socket,
    // where the browser can read why.
    let permit = Arc::clone(&state.sessions).try_acquire_owned().ok();
    let config = Arc::clone(&state.config);
    upgrade
        .protocols([SHELL_PROTOCOL])
        .max_message_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| session::run(socket, config, permit))
}

/// Whether a browser on the request's `Origin` may open a session.
///
/// Browsers send `Origin` with every WebSocket, and a page cannot forge it,
/// so this keeps another site from opening a shell with the cookies or
/// network position of someone who visits it. With no list, the origin must
/// name the host the request was sent to, as behind the console's own proxy.
fn origin_allowed(headers: &HeaderMap, allowed: &[String]) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        // Not a browser: it has no ambient credentials to abuse, and still
        // needs a token.
        return true;
    };
    if !allowed.is_empty() {
        return allowed.iter().any(|allowed| allowed == origin);
    }
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    origin
        .split_once("://")
        .is_some_and(|(_, origin_host)| origin_host == host)
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, header};

    use super::origin_allowed;

    fn headers(origin: Option<&'static str>, host: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static(host));
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
        }
        headers
    }

    #[test]
    fn accepts_the_same_origin_without_a_list() {
        assert!(origin_allowed(
            &headers(Some("http://localhost:8081"), "localhost:8081"),
            &[]
        ));
        assert!(!origin_allowed(
            &headers(Some("https://evil.example"), "localhost:8081"),
            &[]
        ));
    }

    #[test]
    fn accepts_only_listed_origins_with_a_list() {
        let allowed = ["https://console.example.com".to_owned()];

        assert!(origin_allowed(
            &headers(Some("https://console.example.com"), "shell:8083"),
            &allowed
        ));
        assert!(!origin_allowed(
            &headers(Some("https://evil.example"), "shell:8083"),
            &allowed
        ));
    }

    #[test]
    fn accepts_clients_that_are_not_browsers() {
        assert!(origin_allowed(&headers(None, "shell:8083"), &[]));
    }
}
