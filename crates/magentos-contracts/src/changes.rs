//! Proposed-change contracts and validation.
//!
//! A change is the immutable pair of a task's base commit and the result commit
//! an agent published on a branch. Only its status moves after it is proposed.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    AgentId, ChangeId, ProjectId, RepositoryId, TaskId, ValidationError, validate_git_sha,
    validate_lease_epoch,
};

/// Longest accepted branch name, in bytes.
pub const MAX_BRANCH_LENGTH: usize = 255;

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
pub struct ChangeResponse {
    /// Stable change identifier.
    pub id: ChangeId,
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

#[cfg(test)]
mod tests {
    use super::{
        MAX_BRANCH_LENGTH, ProposeChangeRequest, normalize_result_sha, validate_branch_name,
        validate_change_advances_base, validate_propose_change,
    };
    use crate::ValidationError;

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
