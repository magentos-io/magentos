//! Proposed-change contracts and validation.
//!
//! A change is the immutable pair of a task's base commit and the result commit
//! an agent published on a branch. Only its status moves after it is proposed.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    AgentId, ChangeId, Mrn, ProjectId, RepositoryId, TaskId, UserId, ValidationError,
    validate_git_sha, validate_lease_epoch,
};

/// Longest accepted branch name, in bytes.
pub const MAX_BRANCH_LENGTH: usize = 255;
/// Longest review note, in characters.
pub const MAX_REVIEW_NOTE_LENGTH: usize = 2000;

/// Request for publishing the result of a leased task as a change.
///
/// The base commit is not part of the request: it is the task's `base_sha`.
///
/// The proposer is the authenticated agent; unknown fields such as a leftover
/// `agent_id` are refused.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProposeChangeRequest {
    /// Fencing epoch returned by the claim; stale epochs are rejected.
    pub lease_epoch: i64,
    /// Commit the agent produced, as a SHA-1 or SHA-256 Git object ID.
    pub result_sha: String,
    /// Short name of the branch that carries the result, without `refs/heads/`.
    pub branch: String,
}

/// Persisted change returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeResponse {
    /// Stable change identifier.
    pub id: ChangeId,
    /// Public resource name of the change.
    pub mrn: Mrn,
    /// Task the change belongs to.
    pub task_id: TaskId,
    /// Agent that proposed the change.
    pub proposed_by: AgentId,
    /// Fencing epoch the change was proposed under.
    pub lease_epoch: i64,
    /// Harness the proposer declared when it claimed the task. Immutable, and
    /// not rewritten when the agent's profile changes later.
    #[serde(default)]
    pub agent_harness: Option<String>,
    /// Model the proposer declared when it claimed the task. Immutable.
    #[serde(default)]
    pub agent_model: Option<String>,
    /// Immutable baseline, copied from the task.
    pub base_sha: String,
    /// Immutable result commit, lower-case.
    pub result_sha: String,
    /// Short name of the branch that carried the result.
    pub branch: String,
    /// Current change lifecycle state.
    pub status: String,
    /// Optimistic-concurrency version.
    pub version: i64,
    /// When the change was proposed.
    pub created_at: DateTime<Utc>,
}

/// Request for approving or rejecting a change.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReviewChangeRequest {
    /// Why, for the record: what the operator checked, or what is wrong.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub fn validate_review_change(request: &ReviewChangeRequest) -> Result<(), ValidationError> {
    if request
        .note
        .as_ref()
        .is_some_and(|note| note.chars().count() > MAX_REVIEW_NOTE_LENGTH)
    {
        return Err(ValidationError::InvalidReviewNote);
    }
    Ok(())
}

/// The pull request that carries a change.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PullRequestResponse {
    /// Number the Git host assigned.
    pub number: u64,
    /// Address of the pull request for people.
    pub url: String,
    /// Short name of the branch the change lands on.
    pub target_branch: String,
}

/// The latest run of one check on a change's result commit.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeCheckResponse {
    /// Name of the check, such as `test`.
    pub name: String,
    /// Commit the check ran on.
    pub commit_sha: String,
    /// Application that reported the run, when the host says.
    pub app_slug: Option<String>,
    /// `queued`, `in_progress`, or `completed`.
    pub status: String,
    /// Once completed: `success`, `failure`, `neutral`, `cancelled`,
    /// `skipped`, `timed_out`, `action_required`, `stale`, or `unknown`.
    pub conclusion: Option<String>,
    /// When the run finished.
    pub completed_at: Option<DateTime<Utc>>,
    /// When the worker last read it.
    pub observed_at: DateTime<Utc>,
}

/// An operator's verdict on a change.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeReviewResponse {
    /// `approved` or `rejected`.
    pub verdict: String,
    /// The user the operator acted as, when it named one.
    pub user_id: Option<UserId>,
    /// Why, as the operator wrote it.
    pub note: Option<String>,
    /// When the verdict was given.
    pub created_at: DateTime<Utc>,
}

/// Where a change's integration stands: its pull request, the evidence on
/// its result commit, the verdicts, and the policy they are weighed against.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeIntegrationResponse {
    /// The change.
    pub change_id: ChangeId,
    /// Its lifecycle state, as in [`ChangeResponse::status`].
    pub status: String,
    /// The pull request, once the worker opened it.
    pub pull_request: Option<PullRequestResponse>,
    /// Latest run of each check on the result commit, by name.
    pub checks: Vec<ChangeCheckResponse>,
    /// Verdicts, oldest first.
    pub reviews: Vec<ChangeReviewResponse>,
    /// Approvals the repository requires before the worker merges.
    pub required_approvals: u32,
    /// How the worker merges: `merge`, `squash`, or `rebase`.
    pub merge_method: String,
    /// Commit the merge produced on the target branch, once integrated.
    pub merge_sha: Option<String>,
    /// Why the change left the path early, such as which check failed.
    pub outcome: Option<String>,
}

/// One file a change touches, as the Git host compares the base and result.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangedFileResponse {
    /// Path in the result commit.
    pub path: String,
    /// `added`, `modified`, `removed`, `renamed`, or another host word.
    pub status: String,
    /// Lines added.
    pub additions: u64,
    /// Lines removed.
    pub deletions: u64,
    /// The unified diff of the file; absent when the host left it out, as
    /// for a binary or very large file.
    pub patch: Option<String>,
}

/// One commit of a change, from its base to its result.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeCommitResponse {
    /// The commit, in lower case.
    pub sha: String,
    /// First line of its message.
    pub summary: String,
    /// Name of its author, when the host says.
    pub author: Option<String>,
}

/// What a change does to its base, file by file.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeDiffResponse {
    /// The task's base commit.
    pub base_sha: String,
    /// The change's result commit.
    pub result_sha: String,
    /// Commits from the base to the result, oldest first.
    pub commits: Vec<ChangeCommitResponse>,
    /// Files touched, in the host's order.
    pub files: Vec<ChangedFileResponse>,
    /// Whether the host left files out because the change is too large.
    #[serde(default)]
    pub truncated: bool,
}

/// Filters for listing changes: one task's, or across tasks.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ListChangesQuery {
    /// Task whose changes to list; all of them unless `limit` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// Restrict to the tasks of one project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Restrict to the tasks of one repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<RepositoryId>,
    /// Restrict to one lifecycle state, such as `proposed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Maximum number of changes to return. Without a task, it defaults to 50
    /// and is capped at 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// The changes a listing matched, oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListChangesResponse {
    /// The matching changes, including stale and rejected ones.
    pub changes: Vec<ChangeResponse>,
}

/// Validates the parts of a proposal that do not need the task.
pub fn validate_propose_change(request: &ProposeChangeRequest) -> Result<(), ValidationError> {
    validate_lease_epoch(request.lease_epoch)?;
    normalize_result_sha(&request.result_sha)?;
    validate_branch_name(&request.branch)
}

/// Validates a result commit and returns it in lower case.
///
/// Result commits are stored lower-case so the same commit cannot be proposed
/// twice under two spellings.
pub fn normalize_result_sha(value: &str) -> Result<String, ValidationError> {
    validate_git_sha(value).map_err(|_| ValidationError::InvalidResultSha)?;
    Ok(value.to_ascii_lowercase())
}

/// Verifies that a result differs from its base and uses the same hash algorithm.
///
/// Storage calls this once it has loaded the task's `base_sha`.
pub fn validate_change_advances_base(
    base_sha: &str,
    result_sha: &str,
) -> Result<(), ValidationError> {
    if base_sha.len() != result_sha.len() {
        return Err(ValidationError::MismatchedGitObjectFormat);
    }
    if base_sha.eq_ignore_ascii_case(result_sha) {
        return Err(ValidationError::ChangeDoesNotAdvanceBase);
    }

    Ok(())
}

/// Verifies a short Git branch name.
///
/// This is a conservative subset of `git check-ref-format`. It also refuses a
/// leading `-` and a `refs/` prefix, so a name can be passed to a Git command or
/// an API path without being read as an option or a full ref.
pub fn validate_branch_name(value: &str) -> Result<(), ValidationError> {
    let forbidden = |character: char| {
        character.is_control()
            || character.is_whitespace()
            || matches!(character, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    let valid = !value.is_empty()
        && value.len() <= MAX_BRANCH_LENGTH
        && value != "@"
        && !value.starts_with(['-', '/'])
        && !value.starts_with("refs/")
        && !value.ends_with(['/', '.'])
        && !value.contains("..")
        && !value.contains("//")
        && !value.contains("@{")
        && !value.chars().any(forbidden)
        && value
            .split('/')
            .all(|part| !part.starts_with('.') && !part.ends_with(".lock"));
    if !valid {
        return Err(ValidationError::InvalidBranchName);
    }

    Ok(())
}

/// The branch that carries the work done under one lease of a task:
/// `magentos/<task_id>-e<lease_epoch>`.
///
/// Every lease gets its own branch, so an agent whose lease was taken over can
/// never write the branch of the agent after it.
pub fn task_branch(task_id: TaskId, lease_epoch: i64) -> String {
    format!("magentos/{}-e{lease_epoch}", task_id.0)
}

/// The task and lease epoch a [`task_branch`] names, or `None` for any other
/// branch. Only the exact form `task_branch` writes is accepted, so a branch
/// parses back to one lease and is written the same way again.
pub fn parse_task_branch(branch: &str) -> Option<(TaskId, i64)> {
    let rest = branch.strip_prefix("magentos/")?;
    let (task, epoch) = rest.rsplit_once("-e")?;
    let task_id = TaskId(uuid::Uuid::parse_str(task).ok()?);
    let lease_epoch = epoch.parse::<i64>().ok().filter(|epoch| *epoch > 0)?;
    (task_branch(task_id, lease_epoch) == branch).then_some((task_id, lease_epoch))
}

/// Checks that a proposed branch is not the [`task_branch`] of another task
/// or lease: a branch of that form is written only by the holder of its lease,
/// so a change proposed from it must come from that same lease. Other names
/// are left to [`validate_branch_name`].
pub fn validate_proposed_branch(
    task_id: TaskId,
    request: &ProposeChangeRequest,
) -> Result<(), ValidationError> {
    match parse_task_branch(&request.branch) {
        Some(lease) if lease != (task_id, request.lease_epoch) => Err(
            ValidationError::ForeignTaskBranch(task_branch(task_id, request.lease_epoch)),
        ),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_BRANCH_LENGTH, ProposeChangeRequest, normalize_result_sha, parse_task_branch,
        task_branch, validate_branch_name, validate_change_advances_base, validate_propose_change,
        validate_proposed_branch,
    };
    use crate::{TaskId, ValidationError};

    #[test]
    fn a_task_branch_names_the_task_and_the_epoch() {
        let task_id = TaskId(uuid::Uuid::nil());
        let branch = task_branch(task_id, 3);

        assert_eq!(branch, "magentos/00000000-0000-0000-0000-000000000000-e3");
        assert_eq!(validate_branch_name(&branch), Ok(()));
        assert_ne!(task_branch(task_id, 3), task_branch(task_id, 4));
    }

    #[test]
    fn a_task_branch_parses_back_to_its_lease() {
        let task_id = TaskId(uuid::Uuid::new_v4());

        assert_eq!(
            parse_task_branch(&task_branch(task_id, 7)),
            Some((task_id, 7))
        );
    }

    #[test]
    fn a_change_comes_from_the_branch_of_its_own_lease() {
        let task_id = TaskId(uuid::Uuid::new_v4());
        let other_task = TaskId(uuid::Uuid::new_v4());
        let with_branch = |branch: String| ProposeChangeRequest {
            branch,
            ..request()
        };
        let own = task_branch(task_id, 1);

        assert_eq!(
            validate_proposed_branch(task_id, &with_branch(own.clone())),
            Ok(())
        );
        assert_eq!(
            validate_proposed_branch(task_id, &with_branch("feature/x".to_owned())),
            Ok(())
        );
        for foreign in [task_branch(task_id, 2), task_branch(other_task, 1)] {
            assert_eq!(
                validate_proposed_branch(task_id, &with_branch(foreign)),
                Err(ValidationError::ForeignTaskBranch(own.clone()))
            );
        }
    }

    #[test]
    fn other_branches_name_no_lease() {
        let task = uuid::Uuid::from_u128(0xabcd_ef01_2345_6789_abcd_ef01_2345_6789);
        for branch in [
            "main".to_owned(),
            "magentos/task-1".to_owned(),
            format!("magentos/{task}"),
            format!("magentos/{task}-e"),
            format!("magentos/{task}-e0"),
            format!("magentos/{task}-e-1"),
            format!("magentos/{task}-e01"),
            format!("magentos/{task}-e+1"),
            format!("magentos/{}-e1", task.simple()),
            format!("magentos/{}-e1", task.to_string().to_uppercase()),
            format!("other/{task}-e1"),
            format!("magentos/{task}-e1/x"),
        ] {
            assert_eq!(parse_task_branch(&branch), None, "{branch}");
        }
    }

    fn request() -> ProposeChangeRequest {
        ProposeChangeRequest {
            lease_epoch: 1,
            result_sha: "b".repeat(40),
            branch: "magentos/task-1".to_owned(),
        }
    }

    #[test]
    fn accepts_a_well_formed_proposal() {
        assert_eq!(validate_propose_change(&request()), Ok(()));
    }

    #[test]
    fn rejects_a_non_positive_epoch() {
        for epoch in [0, -1] {
            let proposal = ProposeChangeRequest {
                lease_epoch: epoch,
                ..request()
            };
            assert_eq!(
                validate_propose_change(&proposal),
                Err(ValidationError::InvalidLeaseEpoch)
            );
        }
    }

    #[test]
    fn rejects_a_malformed_result_sha() {
        for sha in ["", "abc", &"g".repeat(40), &"a".repeat(41)] {
            let proposal = ProposeChangeRequest {
                result_sha: sha.to_owned(),
                ..request()
            };
            assert_eq!(
                validate_propose_change(&proposal),
                Err(ValidationError::InvalidResultSha),
                "{sha:?}"
            );
        }
    }

    #[test]
    fn rejects_a_malformed_branch() {
        let proposal = ProposeChangeRequest {
            branch: "-delete".to_owned(),
            ..request()
        };
        assert_eq!(
            validate_propose_change(&proposal),
            Err(ValidationError::InvalidBranchName)
        );
    }

    #[test]
    fn result_shas_are_stored_lower_case() {
        assert_eq!(
            normalize_result_sha(&"AbCdEf0123".repeat(4)).unwrap(),
            "abcdef0123".repeat(4)
        );
        assert_eq!(
            normalize_result_sha(&"B".repeat(64)).unwrap(),
            "b".repeat(64)
        );
    }

    #[test]
    fn a_change_must_differ_from_its_base() {
        let base = "a".repeat(40);

        assert_eq!(
            validate_change_advances_base(&base, &"b".repeat(40)),
            Ok(())
        );
        assert_eq!(
            validate_change_advances_base(&base, &base),
            Err(ValidationError::ChangeDoesNotAdvanceBase)
        );
        assert_eq!(
            validate_change_advances_base(&base, &"A".repeat(40)),
            Err(ValidationError::ChangeDoesNotAdvanceBase),
            "the comparison ignores case"
        );
    }

    #[test]
    fn a_change_keeps_the_base_hash_algorithm() {
        assert_eq!(
            validate_change_advances_base(&"a".repeat(40), &"b".repeat(64)),
            Err(ValidationError::MismatchedGitObjectFormat)
        );
        assert_eq!(
            validate_change_advances_base(&"a".repeat(64), &"b".repeat(40)),
            Err(ValidationError::MismatchedGitObjectFormat)
        );
    }

    #[test]
    fn accepts_ordinary_branch_names() {
        for name in [
            "main",
            "magentos/task-1",
            "feat/add-login",
            "release-1.2",
            "a",
            "agent_7/fix.parser",
            "ünïcode/branche",
        ] {
            assert_eq!(validate_branch_name(name), Ok(()), "{name:?}");
        }
        assert_eq!(validate_branch_name(&"a".repeat(MAX_BRANCH_LENGTH)), Ok(()));
    }

    #[test]
    fn rejects_names_git_or_a_command_line_would_misread() {
        for name in [
            "",
            "@",
            "-x",
            "--upload-pack=evil",
            "/lead",
            "trail/",
            "trail.",
            "refs/heads/main",
            "a..b",
            "a//b",
            "a@{b",
            "has space",
            "tab\tchar",
            "new\nline",
            "nul\0byte",
            "del\u{7f}",
            "tilde~1",
            "caret^",
            "colon:name",
            "question?",
            "star*",
            "bracket[",
            "back\\slash",
            ".hidden",
            "dir/.hidden",
            "branch.lock",
            "dir.lock/branch",
        ] {
            assert_eq!(
                validate_branch_name(name),
                Err(ValidationError::InvalidBranchName),
                "{name:?}"
            );
        }
        assert_eq!(
            validate_branch_name(&"a".repeat(MAX_BRANCH_LENGTH + 1)),
            Err(ValidationError::InvalidBranchName)
        );
    }

    #[test]
    fn serializes_the_proposal_with_its_wire_names() {
        let encoded = serde_json::to_value(request()).unwrap();

        assert_eq!(encoded["lease_epoch"], 1);
        assert_eq!(encoded["branch"], "magentos/task-1");
        assert_eq!(encoded["result_sha"], "b".repeat(40));
        assert!(encoded.get("agent_id").is_none());
    }

    #[test]
    fn a_proposal_naming_its_agent_is_refused() {
        // The proposer is the authenticated agent; an outdated client that still
        // sends one must fail loudly instead of acting as someone else.
        let mut body = serde_json::to_value(request()).unwrap();
        body["agent_id"] = serde_json::json!("00000000-0000-0000-0000-000000000000");

        assert!(serde_json::from_value::<ProposeChangeRequest>(body).is_err());
    }
}
