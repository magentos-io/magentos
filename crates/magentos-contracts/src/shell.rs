//! The web shell's WebSocket protocol, between the console's terminal and
//! `magentos-shell`.
//!
//! Control messages are JSON text frames; terminal bytes travel as binary
//! frames in both directions. The browser's first frame must be
//! [`ShellClientMessage::Start`]: the token travels there, never in the URL.

use serde::{Deserialize, Serialize};

use crate::UserId;

/// WebSocket subprotocol of this version of the protocol.
pub const SHELL_PROTOCOL: &str = "io.magentos.shell.v1";
/// Narrowest and widest terminal the shell accepts, in columns.
pub const SHELL_COLUMNS: (u16, u16) = (10, 1000);
/// Shortest and tallest terminal the shell accepts, in rows.
pub const SHELL_ROWS: (u16, u16) = (2, 500);

/// A control message from the browser.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ShellClientMessage {
    /// Opens the session. Must be the first frame, and is sent once.
    Start {
        /// The caller's token, which the session's command line runs under.
        token: String,
        /// The user an operator acts as, as in `X-Magentos-User`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<UserId>,
        /// Terminal width in columns.
        cols: u16,
        /// Terminal height in rows.
        rows: u16,
    },
    /// The terminal changed size.
    Resize {
        /// Terminal width in columns.
        cols: u16,
        /// Terminal height in rows.
        rows: u16,
    },
}

/// A control message from the shell.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ShellServerMessage {
    /// The session started; terminal output follows as binary frames.
    Ready,
    /// The shell process ended. The server closes the socket next.
    Exit {
        /// Its exit code, absent when a signal ended it.
        code: Option<u32>,
    },
    /// The session could not start or was ended by the server.
    Error {
        /// Stable machine-readable code.
        code: ShellErrorCode,
        /// Human-readable explanation.
        message: String,
    },
}

/// Why the shell refused or ended a session.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ShellErrorCode {
    /// The token is missing or the API refused it.
    Unauthorized,
    /// The token is valid, but the API does not grant the shell capability:
    /// an agent token, or the shell is turned off.
    Forbidden,
    /// The shell already runs as many sessions as it may.
    TooManySessions,
    /// A frame did not follow the protocol.
    InvalidMessage,
    /// Nothing was typed for too long.
    IdleTimeout,
    /// The API could not be reached to check the token.
    ApiUnavailable,
    /// The shell process could not be started.
    SpawnFailed,
}

/// Verifies a terminal size against [`SHELL_COLUMNS`] and [`SHELL_ROWS`].
pub fn validate_shell_size(cols: u16, rows: u16) -> bool {
    (SHELL_COLUMNS.0..=SHELL_COLUMNS.1).contains(&cols)
        && (SHELL_ROWS.0..=SHELL_ROWS.1).contains(&rows)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ShellClientMessage, ShellErrorCode, ShellServerMessage, validate_shell_size};

    #[test]
    fn reads_a_start_message_without_a_user() {
        let message: ShellClientMessage = serde_json::from_value(
            json!({"type": "start", "token": "secret", "cols": 80, "rows": 24}),
        )
        .unwrap();

        assert_eq!(
            message,
            ShellClientMessage::Start {
                token: "secret".to_owned(),
                user: None,
                cols: 80,
                rows: 24,
            }
        );
    }

    #[test]
    fn writes_server_messages_tagged_by_type() {
        assert_eq!(
            serde_json::to_value(ShellServerMessage::Exit { code: Some(0) }).unwrap(),
            json!({"type": "exit", "code": 0})
        );
        assert_eq!(
            serde_json::to_value(ShellServerMessage::Error {
                code: ShellErrorCode::TooManySessions,
                message: "busy".to_owned(),
            })
            .unwrap(),
            json!({"type": "error", "code": "TOO_MANY_SESSIONS", "message": "busy"})
        );
    }

    #[test]
    fn bounds_the_terminal_size() {
        assert!(validate_shell_size(80, 24));
        assert!(!validate_shell_size(0, 24));
        assert!(!validate_shell_size(80, 0));
        assert!(!validate_shell_size(5000, 24));
    }
}
