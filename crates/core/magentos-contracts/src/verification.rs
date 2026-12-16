//! Verification settings: how many tests and reviews a change needs, chosen
//! per organisation, project, or repository.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{GuardrailScope, UserId};

/// The sizes a scope chooses. A lower scope may only tighten what it inherits.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VerificationSettings {
    /// Agent reviewers to ask for.
    pub agent_reviewers: u8,
    /// Approving reviews needed, agents and operators together.
    pub quorum: u8,
    /// Of those, how many must come from operators.
    pub human_approvals: u8,
    /// Whether a passing test is needed.
    pub tests: bool,
    /// Whether the test must run in a container.
    pub container_required: bool,
}

impl Default for VerificationSettings {
    /// One operator approval and no tests, as a repository always behaved.
    fn default() -> Self {
        Self {
            agent_reviewers: 0,
            quorum: 1,
            human_approvals: 1,
            tests: false,
            container_required: false,
        }
    }
}

/// A scope's verification settings as the API reports them.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VerificationSettingsResponse {
    /// What the settings belong to.
    pub scope: GuardrailScope,
    /// The organisation, project, or repository.
    pub scope_id: Uuid,
    /// The version, from 1; 0 for a scope that never set any.
    pub version: i32,
    /// The settings.
    pub settings: VerificationSettings,
    /// Who defined them, when a user did.
    pub defined_by: Option<UserId>,
    /// When; absent for a scope that never set any.
    pub defined_at: Option<DateTime<Utc>>,
}

/// The settings in force for a scope after every inherited scope is applied.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EffectiveVerificationResponse {
    /// The settings that apply.
    pub settings: VerificationSettings,
    /// The scopes that set some, widest first.
    pub from: Vec<VerificationSettingsResponse>,
}

/// The longest check name, test tail, or finding, in characters.
pub const MAX_VERIFICATION_TEXT: usize = 4000;
/// The most checks in a test, and findings in a review.
pub const MAX_VERIFICATION_ITEMS: usize = 100;

/// How far a check of a test got.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum VerificationCheckStatus {
    /// Not finished.
    Running,
    /// Succeeded.
    Passed,
    /// Failed.
    Failed,
    /// Not run.
    Skipped,
}

impl VerificationCheckStatus {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// One check of a test, such as `fmt`, `clippy`, or `test`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VerificationCheck {
    /// The check's name.
    pub name: String,
    /// How far it got.
    pub status: VerificationCheckStatus,
    /// The end of its redacted output.
    #[serde(default)]
    pub tail: String,
    /// How long it ran, in milliseconds.
    #[serde(default)]
    pub duration_ms: u64,
}

/// What a verification task reports.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum VerificationSubmission {
    /// The checks of a test, so far or finished.
    Test {
        /// The commit that was tested.
        commit_sha: String,
        /// Whether it ran in a fresh container.
        container: bool,
        /// Every check, run to the end whether or not an earlier one failed.
        checks: Vec<VerificationCheck>,
        /// The image the container ran, when it did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_digest: Option<String>,
        /// Whether this is the last report: it ends the task.
        done: bool,
    },
    /// A review of a commit; it ends the task.
    Review {
        /// The commit that was reviewed.
        commit_sha: String,
        /// Whether the reviewer approves.
        approved: bool,
        /// What it found.
        #[serde(default)]
        findings: Vec<String>,
    },
}

/// A verification task's report, under its lease.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SubmitVerificationRequest {
    /// Fencing epoch returned by the claim.
    pub lease_epoch: i64,
    /// What it reports.
    #[serde(flatten)]
    pub submission: VerificationSubmission,
}

/// Verifies a report's shape and size.
pub fn validate_submit_verification(
    request: &SubmitVerificationRequest,
) -> Result<(), crate::ValidationError> {
    use crate::ValidationError::InvalidVerification as Invalid;
    crate::validate_lease_epoch(request.lease_epoch)?;
    let too_long = |text: &str| text.chars().count() > MAX_VERIFICATION_TEXT;
    match &request.submission {
        VerificationSubmission::Test {
            commit_sha, checks, ..
        } => {
            crate::validate_git_sha(commit_sha)?;
            if checks.len() > MAX_VERIFICATION_ITEMS {
                return Err(Invalid("a test has at most 100 checks".to_owned()));
            }
            for check in checks {
                if check.name.trim().is_empty() || check.name.chars().count() > 100 {
                    return Err(Invalid("a check name is 1 to 100 characters".to_owned()));
                }
                if too_long(&check.tail) {
                    return Err(Invalid("a check tail is too long".to_owned()));
                }
            }
        }
        VerificationSubmission::Review {
            commit_sha,
            findings,
            approved,
        } => {
            crate::validate_git_sha(commit_sha)?;
            if findings.len() > MAX_VERIFICATION_ITEMS || findings.iter().any(|f| too_long(f)) {
                return Err(Invalid(
                    "a review's findings are too many or too long".to_owned(),
                ));
            }
            if !approved && findings.is_empty() {
                return Err(Invalid(
                    "a review that rejects says what is wrong".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// Where a change's verification stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum VerificationState {
    /// More tests or reviews are needed.
    Pending,
    /// Every requirement is met.
    Passed,
    /// The change must be reworked.
    Failed,
    /// It cannot pass as configured.
    Blocked,
}

/// A test of a change: its checks so far or at the end.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeTestResponse {
    /// The test task.
    pub task_id: crate::TaskId,
    /// The agent that ran it.
    pub agent_id: Option<Uuid>,
    /// The commit that was tested.
    pub commit_sha: String,
    /// Whether it ran in a fresh container.
    pub container: bool,
    /// Every check.
    pub checks: Vec<VerificationCheck>,
    /// When it last reported.
    pub updated_at: DateTime<Utc>,
}

/// A review of a change, by an operator or an agent.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeAgentReviewResponse {
    /// `human` or `agent`.
    pub reviewer_kind: String,
    /// The agent, or the operator's user when it named one.
    pub reviewer_id: Option<Uuid>,
    /// Whether it approves.
    pub approved: bool,
    /// The commit reviewed; absent for an operator's, which is of the current one.
    pub commit_sha: Option<String>,
    /// What it found.
    pub findings: Vec<String>,
    /// The operator's note, when it left one.
    pub note: Option<String>,
    /// When.
    pub created_at: DateTime<Utc>,
}

/// A change's tests and reviews, the settings that ask for them, and what
/// they amount to.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ChangeVerificationResponse {
    /// The settings in force for the change's repository.
    pub settings: VerificationSettings,
    /// Where it stands.
    pub state: VerificationState,
    /// What is still needed, for people to read.
    pub missing: Vec<String>,
    /// Why it failed or is blocked.
    pub findings: Vec<String>,
    /// The tests, oldest first.
    pub tests: Vec<ChangeTestResponse>,
    /// The reviews, oldest first.
    pub reviews: Vec<ChangeAgentReviewResponse>,
}
