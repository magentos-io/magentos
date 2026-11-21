//! What a terminal needs to authorize a connection in the operator's browser:
//! opening a URL, and, with the `loopback` feature, a listener on localhost
//! for the provider's redirect.
//!
//! The listener only hands back the `code` and `state` the provider sent. The
//! caller posts them to `POST /v1/connections/oauth/complete`, where the API
//! exchanges the code; no token ever reaches the terminal.

use std::{
    io,
    process::{Command, Stdio},
};

#[cfg(feature = "loopback")]
pub use loopback::{Callback, DEFAULT_CALLBACK_PORT, Loopback, LoopbackError};

/// Opens `url` in the operator's default browser.
///
/// The opener's output is discarded, so it cannot write over a terminal UI.
pub fn open_browser(url: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "start"]);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");

    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(feature = "loopback")]
mod loopback {
    use std::{
        io,
        net::{Ipv4Addr, SocketAddr},
        sync::{Arc, Mutex},
        time::Duration,
    };

    use axum::{
        Router,
        extract::{Query, State},
        response::Html,
        routing::get,
    };
    use serde::Deserialize;
    use thiserror::Error;
    use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

    /// Port of the redirect URI the command-line OAuth App registers,
    /// `http://127.0.0.1:50209/callback`.
    pub const DEFAULT_CALLBACK_PORT: u16 = 50209;

    type Sender = oneshot::Sender<Result<Callback, LoopbackError>>;

    /// What the provider redirected with.
    #[derive(Debug, Eq, PartialEq)]
    pub struct Callback {
        /// Authorization code to exchange through the API.
        pub code: String,
        /// The state the API issued, which names the authorization.
        pub state: String,
    }

    /// Why no callback was received.
    #[derive(Debug, Error)]
    pub enum LoopbackError {
        /// The provider redirected with an error, such as the operator
        /// refusing access.
        #[error("{0}")]
        Refused(String),
        /// The redirect lacked the code or the state.
        #[error("the provider callback was missing code or state")]
        Incomplete,
        /// No redirect arrived in time.
        #[error("timed out waiting for the local callback")]
        TimedOut,
        /// The listener ended before a redirect arrived.
        #[error("the local callback listener stopped unexpectedly")]
        Stopped,
    }

    /// A listener on `127.0.0.1` that waits for one redirect to `/callback`.
    ///
    /// It stops after [`Loopback::wait`] returns, or when dropped, which frees
    /// the port.
    pub struct Loopback {
        port: u16,
        received: oneshot::Receiver<Result<Callback, LoopbackError>>,
        shutdown: Option<oneshot::Sender<()>>,
        server: Option<JoinHandle<io::Result<()>>>,
    }

    impl Loopback {
        /// Listens on `127.0.0.1:port`; port 0 picks a free one.
        pub async fn bind(port: u16) -> io::Result<Self> {
            let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
            let port = listener.local_addr()?.port();
            let (sender, received) = oneshot::channel();
            let (shutdown, stop) = oneshot::channel();
            let router = Router::new()
                .route("/callback", get(callback))
                .with_state(Arc::new(Mutex::new(Some(sender))));
            let server = tokio::spawn(async move {
                axum::serve(listener, router)
                    .with_graceful_shutdown(async {
                        let _ = stop.await;
                    })
                    .await
            });
            Ok(Self {
                port,
                received,
                shutdown: Some(shutdown),
                server: Some(server),
            })
        }

        /// The port it listens on.
        pub fn port(&self) -> u16 {
            self.port
        }

        /// Waits up to `timeout` for the first redirect, then stops listening.
        pub async fn wait(mut self, timeout: Duration) -> Result<Callback, LoopbackError> {
            let received = tokio::time::timeout(timeout, &mut self.received).await;
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            // Let the page that tells the operator to close the window go out.
            if let Some(server) = self.server.take() {
                let _ = server.await;
            }
            received
                .map_err(|_| LoopbackError::TimedOut)?
                .map_err(|_| LoopbackError::Stopped)?
        }
    }

    impl Drop for Loopback {
        fn drop(&mut self) {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(server) = self.server.take() {
                server.abort();
            }
        }
    }

    #[derive(Deserialize)]
    struct CallbackQuery {
        code: Option<String>,
        state: Option<String>,
        error: Option<String>,
        error_description: Option<String>,
    }

    async fn callback(
        State(sender): State<Arc<Mutex<Option<Sender>>>>,
        Query(query): Query<CallbackQuery>,
    ) -> Html<&'static str> {
        let result = match (query.error, query.code, query.state) {
            (Some(error), _, _) => Err(LoopbackError::Refused(
                query.error_description.unwrap_or(error),
            )),
            (None, Some(code), Some(state)) => Ok(Callback { code, state }),
            _ => Err(LoopbackError::Incomplete),
        };
        let sender = sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(sender) = sender {
            let _ = sender.send(result);
        }
        Html("<h1>Magentos authorization received</h1><p>You can close this window.</p>")
    }
}
