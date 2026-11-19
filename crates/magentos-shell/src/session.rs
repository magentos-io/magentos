//! One browser terminal: the start handshake, then bytes both ways until the
//! program ends, the browser leaves, or nothing is typed for too long.

use std::{collections::BTreeMap, ffi::OsString, sync::Arc, time::Duration};

use axum::extract::ws::{Message, Utf8Bytes, WebSocket};
use magentos_contracts::{
    ShellClientMessage, ShellErrorCode, ShellServerMessage, UserId, validate_shell_size,
};
use tokio::{sync::OwnedSemaphorePermit, time::Instant};

use crate::{
    authorize::{Refusal, authorize},
    config::ShellConfig,
    pty::{Exit, Home, Launch, Pty},
};

/// How long the browser has to send its start message.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How long output may still arrive once the program has ended.
const DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
/// Directories searched for programs inside a session when the server has no
/// `PATH` of its own to pass on.
const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// Serves one socket. `permit` holds its place among the sessions served at
/// once; `None` means there was none left, and the browser is told so.
pub async fn run(
    mut socket: WebSocket,
    config: Arc<ShellConfig>,
    permit: Option<OwnedSemaphorePermit>,
) {
    let Some(_permit) = permit else {
        refuse(
            &mut socket,
            ShellErrorCode::TooManySessions,
            "The shell is serving as many sessions as it may. Close one or try again later.",
        )
        .await;
        return;
    };

    let start = match tokio::time::timeout(START_TIMEOUT, socket.recv()).await {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str(text.as_str()).ok(),
        _ => None,
    };
    let Some(ShellClientMessage::Start {
        token,
        user,
        cols,
        rows,
    }) = start
    else {
        refuse(
            &mut socket,
            ShellErrorCode::InvalidMessage,
            "The first message must start the session.",
        )
        .await;
        return;
    };
    if !validate_shell_size(cols, rows) {
        refuse(
            &mut socket,
            ShellErrorCode::InvalidMessage,
            "The terminal size is out of range.",
        )
        .await;
        return;
    }
    if let Err(Refusal { code, message }) = authorize(&config.api_url, &token, user).await {
        refuse(&mut socket, code, &message).await;
        return;
    }

    let home = match Home::create(&std::env::temp_dir()) {
        Ok(home) => home,
        Err(error) => {
            tracing::error!(%error, "creating a session's home failed");
            refuse(
                &mut socket,
                ShellErrorCode::SpawnFailed,
                "The shell could not prepare the session.",
            )
            .await;
            return;
        }
    };
    let launch = Launch {
        program: config.program.clone(),
        home: home.path().to_owned(),
        env: environment(&config, &home, &token, user),
        cols,
        rows,
    };
    // The token now lives only in the session's environment.
    drop(token);
    let (pty, exit) = match Pty::spawn(launch) {
        Ok(spawned) => spawned,
        Err(error) => {
            tracing::error!(%error, program = %config.program.display(), "starting a session failed");
            refuse(
                &mut socket,
                ShellErrorCode::SpawnFailed,
                "The shell could not start its program.",
            )
            .await;
            return;
        }
    };
    tracing::info!("shell session started");
    if send(&mut socket, &ShellServerMessage::Ready).await.is_err() {
        return;
    }
    let end = relay(&mut socket, pty, exit, config.idle_timeout).await;
    match end {
        End::Exited(code) => {
            let _ = send(&mut socket, &ShellServerMessage::Exit { code }).await;
        }
        End::Idle => {
            let _ = send(
                &mut socket,
                &ShellServerMessage::Error {
                    code: ShellErrorCode::IdleTimeout,
                    message: "The session was closed after a long time without input.".to_owned(),
                },
            )
            .await;
        }
        End::Left => {}
    }
    let _ = socket.send(Message::Close(None)).await;
    tracing::info!(?end, "shell session ended");
    // `home` drops here, after the program has been ended with the terminal.
}

/// Why a session ended.
#[derive(Debug)]
enum End {
    /// The program exited, with this code.
    Exited(Option<u32>),
    /// The browser closed the socket.
    Left,
    /// Nothing was typed for the idle timeout.
    Idle,
}

/// Moves bytes between the socket and the terminal until the session ends.
async fn relay(socket: &mut WebSocket, mut pty: Pty, exit: Exit, idle_timeout: Duration) -> End {
    let idle = tokio::time::sleep(idle_timeout);
    tokio::pin!(idle);
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Binary(bytes))) => {
                    idle.as_mut().reset(Instant::now() + idle_timeout);
                    if pty.input.send(bytes.to_vec()).is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    match serde_json::from_str::<ShellClientMessage>(text.as_str()) {
                        Ok(ShellClientMessage::Resize { cols, rows }) if validate_shell_size(cols, rows) => {
                            pty.resize(cols, rows);
                        }
                        _ => tracing::debug!("ignored a control message"),
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => return End::Left,
            },
            output = pty.output.recv() => match output {
                Some(bytes) => {
                    if socket.send(Message::Binary(bytes.into())).await.is_err() {
                        return End::Left;
                    }
                }
                None => break,
            },
            () = &mut idle => return End::Idle,
        }
    }
    // The terminal has nothing more to say: the program ended or is ending.
    // Pass on what it wrote last, then its exit code.
    let drain = tokio::time::sleep(DRAIN_TIMEOUT);
    tokio::pin!(drain);
    loop {
        tokio::select! {
            output = pty.output.recv() => match output {
                Some(bytes) => {
                    if socket.send(Message::Binary(bytes.into())).await.is_err() {
                        return End::Left;
                    }
                }
                None => break,
            },
            () = &mut drain => break,
        }
    }
    drop(pty);
    End::Exited(exit.await.ok().flatten())
}

/// The session's whole environment: what the command line needs, and none of
/// the server's own variables.
fn environment(
    config: &ShellConfig,
    home: &Home,
    token: &str,
    user: Option<UserId>,
) -> BTreeMap<String, OsString> {
    let mut env = BTreeMap::from([
        ("HOME".to_owned(), home.path().as_os_str().to_owned()),
        // The server's own search path, so that a `magentos` it can run, as
        // in a source checkout, sessions can run too. It holds no secret.
        (
            "PATH".to_owned(),
            std::env::var_os("PATH").unwrap_or_else(|| DEFAULT_PATH.into()),
        ),
        ("TERM".to_owned(), "xterm-256color".into()),
        ("COLORTERM".to_owned(), "truecolor".into()),
        ("LANG".to_owned(), "C.UTF-8".into()),
        ("SHELL".to_owned(), config.program.as_os_str().to_owned()),
        (
            "MAGENTOS_API_URL".to_owned(),
            config.api_url.as_str().into(),
        ),
        ("MAGENTOS_TOKEN".to_owned(), token.into()),
        // `history` stays in the session's home, which goes with it.
        (
            "HISTFILE".to_owned(),
            home.path().join(".history").into_os_string(),
        ),
        ("PS1".to_owned(), "magentos:\\w$ ".into()),
    ]);
    if let Some(user) = user {
        env.insert("MAGENTOS_USER_ID".to_owned(), user.0.to_string().into());
    }
    env
}

async fn send(socket: &mut WebSocket, message: &ShellServerMessage) -> Result<(), axum::Error> {
    let text = serde_json::to_string(message).expect("shell messages serialize");
    socket.send(Message::Text(Utf8Bytes::from(text))).await
}

async fn refuse(socket: &mut WebSocket, code: ShellErrorCode, message: &str) {
    tracing::info!(?code, "shell session refused");
    let _ = send(
        socket,
        &ShellServerMessage::Error {
            code,
            message: message.to_owned(),
        },
    )
    .await;
    let _ = socket.send(Message::Close(None)).await;
}
