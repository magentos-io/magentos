//! Adapters for external providers: issue trackers, which are read and
//! normalized to the Magentos contracts, and Git hosts, whose branches, pull
//! requests, and checks Magentos inspects and acts on; and the vault that
//! keeps the values of scoped secrets.
//!
//! This crate performs network I/O and must never be called while a database
//! transaction is open.

mod adapter;
mod context;
mod environment_target;
mod error;
mod git_host;
mod github;
mod http;
mod openbao;
mod secrets;

pub use adapter::{TrackerAdapter, TrackerRegistry};
pub use context::TrackerContext;
#[cfg(feature = "testing")]
pub use environment_target::InMemoryEnvironmentTarget;
pub use environment_target::{
    EnvironmentTargetAdapter, EnvironmentTargetRegistry, RemoteState, RemoteTarget, RemoteVariable,
};
pub use error::ProviderError;
pub use git_host::{
    BaseRelation, BranchCheckError, BranchInspection, ChangedFile, CheckConclusion, CheckRun,
    CheckStatus, ComparedCommit, Comparison, Directory, DirectoryEntry, FileContent,
    GitHostAdapter, GitHostRegistry, GitHttpAuthorization, MergeMethod, MergeOutcome,
    NewPullRequest, PullRequest, PullRequestState,
};
pub use github::GithubAdapter;
pub use http::TrackerHttp;
pub use openbao::{OpenBaoAuth, OpenBaoSettings, OpenBaoStore};
#[cfg(feature = "testing")]
pub use secrets::InMemorySecretStore;
pub use secrets::{SecretStore, SecretStoreError, secret_path};
