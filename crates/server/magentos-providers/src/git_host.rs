//! The provider-neutral interface to a Git host's branches, pull requests, and
//! checks, and its registry.
//!
//! Magentos never pushes to a protected ref itself. It inspects what an agent
//! published, opens a pull request for it, observes the checks the host ran,
//! and merges only the exact commit it validated. Every call here performs
//! network I/O and must never be made while a database transaction is open.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use magentos_contracts::{CodeEntryKind, CodeOmitted};
use magentos_domain::BaseUrlPolicy;
use thiserror::Error;
use url::Url;

use crate::{GithubAdapter, ProviderError, TrackerContext, TrackerHttp};

/// Operates on the branches and pull requests of one kind of Git host.
///
/// Implementations hold no credentials: each call receives the connection's
/// [`TrackerContext`]. `target` names the repository in the host's own terms
/// (`owner/repo` for GitHub).
#[async_trait]
pub trait GitHostAdapter: Send + Sync {
    /// Registry key, the same value as the connection's provider kind.
    fn kind(&self) -> &str;

    /// Derives the host's name for a repository from its Git remote URL, such
    /// as `acme/app` for `https://github.com/acme/app.git`.
    fn repository_target(&self, remote: &Url) -> Result<String, ProviderError>;

    /// Reads the commit `branch` points to, lower-cased.
    async fn branch_head(
        &self,
        context: &TrackerContext,
        target: &str,
        branch: &str,
    ) -> Result<String, ProviderError>;

    /// Reads where `branch` points and how it relates to `base_sha`.
    ///
    /// The relation is computed against the commit the branch pointed to when
    /// it was read, which is the `head_sha` returned, so the two facts always
    /// describe the same commit even if the branch moves afterwards.
    async fn inspect_branch(
        &self,
        context: &TrackerContext,
        target: &str,
        branch: &str,
        base_sha: &str,
    ) -> Result<BranchInspection, ProviderError>;

    /// Opens a pull request from `request.branch` into `request.base_branch`.
    async fn create_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        request: &NewPullRequest,
    ) -> Result<PullRequest, ProviderError>;

    /// Returns the newest pull request, in any state, whose head is `branch`.
    ///
    /// This is how a crashed creation is reconciled: look first, create only
    /// when nothing open exists.
    async fn find_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        branch: &str,
    ) -> Result<Option<PullRequest>, ProviderError>;

    /// Reads one pull request, including whether the host can merge it.
    async fn get_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        number: u64,
    ) -> Result<PullRequest, ProviderError>;

    /// Lists the latest check run of each check on `commit_sha`.
    async fn list_check_runs(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
    ) -> Result<Vec<CheckRun>, ProviderError>;

    /// Lists the commits on `head_sha` that `base_sha` lacks, and the files
    /// they change, as the host reports them.
    async fn compare(
        &self,
        context: &TrackerContext,
        target: &str,
        base_sha: &str,
        head_sha: &str,
    ) -> Result<Comparison, ProviderError>;

    /// Lists the entries of the directory at `path` as they were at
    /// `commit_sha`. An empty `path` is the repository root.
    ///
    /// The commit is a SHA, never a branch name, so a push between two calls
    /// cannot make a listing and a file read describe different trees.
    async fn read_directory(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
        path: &str,
    ) -> Result<Directory, ProviderError>;

    /// Reads the file at `path` as it was at `commit_sha`.
    ///
    /// A file larger than `max_bytes`, and one that is not UTF-8 text, is
    /// described but not returned.
    async fn read_file(
        &self,
        context: &TrackerContext,
        target: &str,
        commit_sha: &str,
        path: &str,
        max_bytes: u64,
    ) -> Result<FileContent, ProviderError>;

    /// Merges a pull request only if its head is still `expected_head_sha`.
    ///
    /// The commit is a required argument so that a merge can never land code
    /// other than the one that was validated. A pull request that is already
    /// merged is reported as [`MergeOutcome::NotMergeable`]: read it with
    /// [`get_pull_request`](Self::get_pull_request) to tell the cases apart.
    async fn merge_pull_request(
        &self,
        context: &TrackerContext,
        target: &str,
        number: u64,
        expected_head_sha: &str,
        method: MergeMethod,
    ) -> Result<MergeOutcome, ProviderError>;

    /// The `Authorization` header Git sends to the host's smart HTTP endpoint
    /// to fetch and push with the connection's credential.
    ///
    /// Used by the Git proxy only, which hands it to Git through the
    /// environment so it never appears in a command line or a config file.
    fn git_http_authorization(
        &self,
        context: &TrackerContext,
    ) -> Result<GitHttpAuthorization, ProviderError> {
        let _ = context;
        Err(ProviderError::Unsupported(format!(
            "{} does not support Git over HTTP through Magentos",
            self.kind()
        )))
    }
}

/// The value of an `Authorization` header for a Git host's smart HTTP
/// endpoint. It holds a credential, so its `Debug` output is redacted.
#[derive(Clone)]
pub struct GitHttpAuthorization(String);

impl GitHttpAuthorization {
    /// Wraps a header value such as `Basic …`.
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The header value, for Git's `http.extraHeader`.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for GitHttpAuthorization {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("GitHttpAuthorization(<redacted>)")
    }
}

/// How a branch head relates to a base commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BaseRelation {
    /// The branch points at the base commit itself.
    Identical,
    /// The base is an ancestor of the head: the branch builds on the base.
    HeadAhead,
    /// The head is an ancestor of the base: the branch has fallen behind.
    HeadBehind,
    /// Both sides have commits the other lacks.
    Diverged,
}

/// Where a branch points and how that commit relates to a base commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchInspection {
    /// Commit the branch pointed to when it was read, in lower case.
    pub head_sha: String,
    /// How `head_sha` relates to the base commit that was asked about.
    pub relation: BaseRelation,
    /// Commits on the head that the base lacks.
    pub ahead_by: u64,
    /// Commits on the base that the head lacks.
    pub behind_by: u64,
}

impl BranchInspection {
    /// Checks that the branch carries `result_sha` as a proper successor of the base.
    pub fn verify_result(&self, result_sha: &str) -> Result<(), BranchCheckError> {
        if !self.head_sha.eq_ignore_ascii_case(result_sha) {
            return Err(BranchCheckError::HeadDiffers {
                actual: self.head_sha.clone(),
            });
        }
        match self.relation {
            BaseRelation::HeadAhead => Ok(()),
            BaseRelation::Identical => Err(BranchCheckError::NoNewCommits),
            BaseRelation::HeadBehind | BaseRelation::Diverged => {
                Err(BranchCheckError::BaseNotAncestor)
            }
        }
    }
}

/// Why a branch does not carry the result an agent proposed.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum BranchCheckError {
    /// The branch points at another commit than the one proposed.
    #[error("the branch points at {actual}, not at the proposed result")]
    HeadDiffers {
        /// Commit the branch actually points at.
        actual: String,
    },
    /// The branch holds no commit beyond the task's base.
    #[error("the branch has no commits beyond the task base")]
    NoNewCommits,
    /// The branch does not build on the task's base.
    #[error("the branch does not descend from the task base")]
    BaseNotAncestor,
}

/// A pull request to open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewPullRequest {
    /// Short name of the branch that carries the change.
    pub branch: String,
    /// Short name of the branch the change should land on.
    pub base_branch: String,
    /// Title shown to reviewers.
    pub title: String,
    /// Description shown to reviewers.
    pub body: String,
}

/// Lifecycle of a pull request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PullRequestState {
    /// Open and awaiting merge or closure.
    Open,
    /// Closed without being merged.
    Closed,
    /// Merged into its base branch.
    Merged,
}

/// A pull request as the host reports it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PullRequest {
    /// Number the host assigned within the repository.
    pub number: u64,
    /// Address of the pull request for people.
    pub url: String,
    /// Where the pull request is in its lifecycle.
    pub state: PullRequestState,
    /// Commit the head branch pointed to when the pull request was read.
    pub head_sha: String,
    /// Short name of the branch that carries the change.
    pub head_branch: String,
    /// Short name of the branch the change lands on.
    pub base_branch: String,
    /// Whether the host can merge it. `None` while the host is still computing
    /// it, and always `None` in listings.
    pub mergeable: Option<bool>,
    /// Once merged, the commit the merge produced on the base branch.
    pub merge_commit_sha: Option<String>,
}

/// What a head commit adds to a base commit.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Comparison {
    /// Commits on the head that the base lacks, oldest first.
    pub commits: Vec<ComparedCommit>,
    /// Files those commits change.
    pub files: Vec<ChangedFile>,
    /// Whether the host left files out because the comparison is too large.
    pub truncated: bool,
}

/// The entries of one directory at a commit.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Directory {
    /// Directories first, then the rest, each group by name.
    pub entries: Vec<DirectoryEntry>,
    /// Whether the host left entries out because the directory is too large.
    pub truncated: bool,
}

/// One entry of a directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    /// Name inside its directory.
    pub name: String,
    /// Path from the repository root.
    pub path: String,
    /// What the entry is.
    pub kind: CodeEntryKind,
    /// Size in bytes; absent for directories and submodules.
    pub size: Option<u64>,
    /// The host's object id for the entry.
    pub sha: String,
}

/// A file at a commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileContent {
    /// The host's object id for the file.
    pub sha: String,
    /// Size in bytes.
    pub size: u64,
    /// The file as UTF-8 text; absent when `omitted` says why.
    pub content: Option<String>,
    /// Why `content` is absent.
    pub omitted: Option<CodeOmitted>,
}

/// One commit of a comparison.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComparedCommit {
    /// The commit, in lower case.
    pub sha: String,
    /// First line of its message.
    pub summary: String,
    /// Name of its author, when the host says.
    pub author: Option<String>,
}

/// One file a comparison changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangedFile {
    /// Path in the head commit.
    pub path: String,
    /// `added`, `removed`, `modified`, `renamed`, or another host word.
    pub status: String,
    /// Lines added.
    pub additions: u64,
    /// Lines removed.
    pub deletions: u64,
    /// Unified diff of the file, absent for binary or very large files.
    pub patch: Option<String>,
}

/// Progress of one check run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckStatus {
    /// Created but not started, including every host-specific waiting state.
    Queued,
    /// Running.
    InProgress,
    /// Finished; the conclusion says how.
    Completed,
}

/// Outcome of a finished check run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckConclusion {
    /// Every step passed.
    Success,
    /// A step failed.
    Failure,
    /// Finished without a verdict either way.
    Neutral,
    /// Cancelled before it finished.
    Cancelled,
    /// Not run, for example because a condition excluded it.
    Skipped,
    /// Ran out of time.
    TimedOut,
    /// Waiting on a person.
    ActionRequired,
    /// Superseded by a newer run.
    Stale,
    /// A conclusion this adapter does not know. Never counts as passing.
    Unknown,
}

impl CheckConclusion {
    /// Returns whether the host treats this conclusion as satisfying a
    /// required check: success, neutral, and skipped.
    pub fn is_passing(self) -> bool {
        matches!(self, Self::Success | Self::Neutral | Self::Skipped)
    }
}

/// One run of one check against one commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckRun {
    /// Name of the check.
    pub name: String,
    /// Commit the run was made against, in lower case.
    pub head_sha: String,
    /// Slug of the application that reported the run, when the host says.
    ///
    /// Anyone with write access can name a status "ci", so a policy that
    /// relies on a check should pin it to the application that runs it.
    pub app_slug: Option<String>,
    /// Progress of the run.
    pub status: CheckStatus,
    /// Outcome, present once the run is completed.
    pub conclusion: Option<CheckConclusion>,
    /// When the run finished, if it has.
    pub completed_at: Option<DateTime<Utc>>,
}

/// How a pull request is merged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergeMethod {
    /// A merge commit.
    Merge,
    /// A single squashed commit.
    Squash,
    /// The commits replayed onto the base.
    Rebase,
}

impl MergeMethod {
    /// Returns the name the host API uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }
}

/// What came of asking the host to merge a pull request.
///
/// A refusal is an expected result of racing other writers, not a failure of
/// the call, so it is reported here and not as a [`ProviderError`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MergeOutcome {
    /// The host merged exactly the commit that was expected.
    Merged {
        /// Commit the merge produced on the base branch.
        merge_sha: String,
    },
    /// The head moved after it was validated, so nothing was merged.
    HeadMoved,
    /// The host declined: conflicts, unmet protection rules, or already merged.
    NotMergeable {
        /// The host's explanation.
        reason: String,
    },
}

/// Git host adapters indexed by provider kind.
#[derive(Clone, Default)]
pub struct GitHostRegistry {
    adapters: HashMap<String, Arc<dyn GitHostAdapter>>,
}

impl GitHostRegistry {
    /// Registers the built-in Git host adapters over one hardened transport.
    pub fn with_builtin(policy: BaseUrlPolicy) -> Self {
        let http = TrackerHttp::new(policy);
        let mut registry = Self::default();
        registry.register(GithubAdapter::new(http));
        registry
    }

    /// Registers or replaces the adapter for its provider kind.
    pub fn register(&mut self, adapter: impl GitHostAdapter + 'static) {
        self.adapters
            .insert(adapter.kind().to_owned(), Arc::new(adapter));
    }

    /// Resolves the adapter for a provider kind.
    pub fn get(&self, provider: &str) -> Result<Arc<dyn GitHostAdapter>, ProviderError> {
        self.adapters.get(provider).cloned().ok_or_else(|| {
            ProviderError::Unsupported(format!(
                "provider {provider} does not support Git host operations"
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use magentos_domain::BaseUrlPolicy;

    use super::{
        BaseRelation, BranchCheckError, BranchInspection, CheckConclusion, GitHostRegistry,
        MergeMethod,
    };
    use crate::ProviderError;

    fn inspection(head: &str, relation: BaseRelation) -> BranchInspection {
        BranchInspection {
            head_sha: head.to_owned(),
            relation,
            ahead_by: 1,
            behind_by: 0,
        }
    }

    #[test]
    fn a_branch_that_builds_on_the_base_and_matches_the_result_is_accepted() {
        let head = "b".repeat(40);

        assert_eq!(
            inspection(&head, BaseRelation::HeadAhead).verify_result(&head),
            Ok(())
        );
        assert_eq!(
            inspection(&head, BaseRelation::HeadAhead).verify_result(&head.to_ascii_uppercase()),
            Ok(()),
            "the comparison ignores case"
        );
    }

    #[test]
    fn a_branch_that_moved_is_refused_and_names_where_it_points() {
        let result = inspection(&"c".repeat(40), BaseRelation::HeadAhead)
            .verify_result(&"b".repeat(40))
            .unwrap_err();

        assert_eq!(
            result,
            BranchCheckError::HeadDiffers {
                actual: "c".repeat(40)
            }
        );
    }

    #[test]
    fn a_head_that_does_not_match_is_reported_before_its_relation() {
        let result = inspection(&"c".repeat(40), BaseRelation::Diverged)
            .verify_result(&"b".repeat(40))
            .unwrap_err();

        assert!(matches!(result, BranchCheckError::HeadDiffers { .. }));
    }

    #[test]
    fn only_a_branch_ahead_of_the_base_is_a_valid_result() {
        let head = "b".repeat(40);

        assert_eq!(
            inspection(&head, BaseRelation::Identical).verify_result(&head),
            Err(BranchCheckError::NoNewCommits)
        );
        for relation in [BaseRelation::HeadBehind, BaseRelation::Diverged] {
            assert_eq!(
                inspection(&head, relation).verify_result(&head),
                Err(BranchCheckError::BaseNotAncestor),
                "{relation:?}"
            );
        }
    }

    #[test]
    fn passing_conclusions_are_the_ones_the_host_accepts_for_required_checks() {
        for conclusion in [
            CheckConclusion::Success,
            CheckConclusion::Neutral,
            CheckConclusion::Skipped,
        ] {
            assert!(conclusion.is_passing(), "{conclusion:?}");
        }
        for conclusion in [
            CheckConclusion::Failure,
            CheckConclusion::Cancelled,
            CheckConclusion::TimedOut,
            CheckConclusion::ActionRequired,
            CheckConclusion::Stale,
            CheckConclusion::Unknown,
        ] {
            assert!(!conclusion.is_passing(), "{conclusion:?}");
        }
    }

    #[test]
    fn merge_methods_use_the_host_names() {
        assert_eq!(MergeMethod::Merge.as_str(), "merge");
        assert_eq!(MergeMethod::Squash.as_str(), "squash");
        assert_eq!(MergeMethod::Rebase.as_str(), "rebase");
    }

    #[test]
    fn builtin_registry_serves_github_only_for_now() {
        let registry = GitHostRegistry::with_builtin(BaseUrlPolicy::default());

        assert!(registry.get("github").is_ok());
        for provider in ["gitlab", "jira", "generic_git", "unknown"] {
            assert!(
                matches!(registry.get(provider), Err(ProviderError::Unsupported(_))),
                "{provider}"
            );
        }
    }
}
