//! Adapters for external providers: issue trackers, which are read and
//! normalized to the Magentos contracts, and Git hosts, whose branches, pull
//! requests, and checks Magentos inspects and acts on.
//!
//! This crate performs network I/O and must never be called while a database
//! transaction is open.

mod adapter;
mod context;
mod error;
mod git_host;
mod github;
mod http;

pub use adapter::{TrackerAdapter, TrackerRegistry};
pub use context::TrackerContext;
pub use error::ProviderError;
pub use git_host::{
    BaseRelation, BranchCheckError, BranchInspection, ChangedFile, CheckConclusion, CheckRun,
    CheckStatus, ComparedCommit, Comparison, Directory, DirectoryEntry, FileContent,
    GitHostAdapter, GitHostRegistry, GitHttpAuthorization, MergeMethod, MergeOutcome,
    NewPullRequest, PullRequest, PullRequestState,
};
pub use github::GithubAdapter;
pub use http::TrackerHttp;
