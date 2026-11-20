//! Rust client for the Magentos HTTP API, shared by the CLI, the MCP adapter,
//! and the terminal and desktop consoles.
//!
//! Clients reach Magentos only through the API and never open its database.
//! [`ApiClient`] holds the base URL and credentials. Its typed calls decode
//! answers, and failures into [`ApiError`] from the API's error envelope.
//! [`ApiClient::change_log_stream`] follows the change log as it is written,
//! resuming after dropped connections. [`ApiClient::http`] serves routes that
//! have no typed call yet. [`oauth`] opens the operator's browser and, with
//! the `loopback` feature, receives an OAuth redirect on localhost.
//! [`session`] signs people in at the identity service and keeps them signed
//! in: give a [`session::Session`] to [`ClientBuilder::session`].

mod client;
mod error;
pub mod oauth;
pub mod session;
pub mod sse;
mod stream;

pub use client::{
    ApiClient, ClientBuilder, ClientError, TaskFilter, derived_key, git_proxy_repository,
    git_remote_url, idempotency_key, parse_lifetime,
};
pub use error::{API_UNREACHABLE, ApiError, INTERNAL_ERROR, VALIDATION_FAILED};
pub use stream::{ChangeLogStream, Commit, StreamItem};
