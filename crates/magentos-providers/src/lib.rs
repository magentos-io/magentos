//! Issue-tracker adapters that read repositories and issues from external
//! providers and normalize them to the Magentos contracts.
//!
//! This crate performs network I/O and must never be called while a database
//! transaction is open.

mod adapter;
mod context;
mod error;
mod github;
mod http;

pub use adapter::{TrackerAdapter, TrackerRegistry};
pub use context::TrackerContext;
pub use error::ProviderError;
pub use github::GithubAdapter;
pub use http::TrackerHttp;
