//! The Git proxy: agents clone, fetch, and push through Magentos with their own
//! token, and never hold a credential of the Git host.
//!
//! It speaks Git's smart HTTP protocol on `/git/<repository_id>.git` and runs
//! `git upload-pack` and `git receive-pack` on a mirror of the repository, a
//! disposable cache rebuilt from the host. A push is accepted for one branch
//! only, the task branch of the lease the agent holds: the API checks the lease
//! before anything is received, then the mirror's `pre-receive` hook checks the
//! commits and forwards the branch to the host with the repository's
//! connection. A push the hook refuses never reaches the host.
//!
//! No database transaction is open while Git runs.

mod auth;
mod command;
mod error;
pub(crate) mod hook;
mod mirror;
mod pktline;
mod service;

use std::{path::PathBuf, time::Duration};

use axum::{
    Router,
    routing::{get, post},
};
use tower_http::decompression::RequestDecompressionLayer;

pub(crate) use mirror::Mirrors;

use crate::state::AppState;

/// Settings of the Git proxy. Without them, `/git` answers that the proxy is off.
#[derive(Clone, Debug)]
pub struct GitProxySettings {
    /// Directory that holds one bare mirror per repository.
    pub mirror_dir: PathBuf,
    /// The program the mirrors' `pre-receive` hook runs as
    /// `<program> git-hook pre-receive`: the `magentos-api` binary.
    pub hook_program: PathBuf,
    /// Largest request body a push or fetch may send.
    pub max_request_bytes: u64,
    /// How long a mirror is served without fetching from the host again.
    pub fetch_interval: Duration,
    /// Whether repositories may have `file://` remotes, for tests only: a
    /// remote is chosen by the operator, but a local path should never be
    /// reachable through the API in a deployment.
    pub allow_local_remotes: bool,
}

impl GitProxySettings {
    /// Default largest request body: 256 MiB.
    pub const DEFAULT_MAX_REQUEST_BYTES: u64 = 256 * 1024 * 1024;
    /// Default interval between two fetches of a mirror.
    pub const DEFAULT_FETCH_INTERVAL: Duration = Duration::from_secs(10);

    /// Settings with the defaults, for mirrors in `mirror_dir` whose hook runs
    /// `hook_program`.
    pub fn new(mirror_dir: PathBuf, hook_program: PathBuf) -> Self {
        Self {
            mirror_dir,
            hook_program,
            max_request_bytes: Self::DEFAULT_MAX_REQUEST_BYTES,
            fetch_interval: Self::DEFAULT_FETCH_INTERVAL,
            allow_local_remotes: false,
        }
    }
}

/// The Git smart HTTP routes. They authenticate on their own, with Basic or
/// Bearer, because Git clients send the token as a password.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/git/{repository}/info/refs", get(service::info_refs))
        .route(
            "/git/{repository}/git-upload-pack",
            post(service::upload_pack),
        )
        .route(
            "/git/{repository}/git-receive-pack",
            post(service::receive_pack),
        )
        // Git compresses large fetch negotiations with gzip.
        .layer(RequestDecompressionLayer::new())
}
