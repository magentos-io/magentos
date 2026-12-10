//! Provider-neutral issue-tracker contracts shared by GitHub, GitLab, and Jira.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{ValidationError, validate_list_limit, validate_required};

/// Page size applied when a caller does not request one.
pub const DEFAULT_TRACKER_PAGE_SIZE: u32 = 30;
/// Largest page a caller may request from a tracker.
pub const MAX_TRACKER_PAGE_SIZE: u32 = 100;
/// Longest accepted issue title, the strictest limit among supported trackers.
pub const MAX_TRACKER_TITLE_LENGTH: usize = 255;
/// Longest accepted issue body, GitHub's limit.
pub const MAX_TRACKER_DESCRIPTION_LENGTH: usize = 65_536;
/// Longest accepted opaque pagination cursor.
pub const MAX_TRACKER_CURSOR_LENGTH: usize = 256;

/// Provider-neutral issue lifecycle state.
///
/// GitHub and GitLab only distinguish `Open` from `Done`; a request for
/// `InProgress` against them is an unsupported operation.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum TrackerState {
    /// The issue has not been started.
    Open,
    /// The issue is being worked on.
    InProgress,
    /// The issue is resolved or closed.
    Done,
}

/// An issue read from an external tracker, normalized across providers.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TrackerIssue {
    /// Canonical provider identifier, such as `owner/repo#42` or `PROJ-1`.
    pub external_id: String,
    /// Issue title or summary.
    pub title: String,
    /// Plain-text issue body.
    pub description: String,
    /// Normalized lifecycle state.
    pub state: TrackerState,
    /// Human-facing issue URL.
    pub url: Option<String>,
    /// Labels attached to the issue.
    pub labels: Vec<String>,
    /// Login or display names of the assignees.
    pub assignees: Vec<String>,
    /// Last modification time reported by the tracker.
    pub updated_at: Option<DateTime<Utc>>,
    /// Opaque tracker version used to detect later changes.
    pub version: Option<String>,
}

/// The kind of container a tracker exposes for discovery.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum TrackerContainerKind {
    /// A Git repository (GitHub, GitLab).
    Repository,
    /// A tracker project (Jira).
    Project,
}

/// A repository or project discovered through a connection.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TrackerContainer {
    /// Whether this is a repository or a tracker project.
    pub kind: TrackerContainerKind,
    /// Value to pass as the `target` of issue operations.
    pub target: String,
    /// Human-readable name.
    pub name: String,
    /// Human-facing URL.
    pub url: Option<String>,
    /// Default branch, for repositories.
    pub default_ref: Option<String>,
}

/// One page of tracker results with an opaque cursor for the next page.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TrackerPage<T> {
    /// Items on this page.
    pub items: Vec<T>,
    /// Cursor to request the next page; absent on the last page.
    pub next_cursor: Option<String>,
}

/// Pagination controls for tracker reads.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TrackerPageRequest {
    /// Maximum items to return; the server applies a default and a cap.
    pub limit: Option<u32>,
    /// Cursor returned by a previous page.
    pub cursor: Option<String>,
}

impl TrackerPageRequest {
    /// Returns the page size after applying the default and the cap.
    pub fn effective_limit(&self) -> u32 {
        self.limit
            .unwrap_or(DEFAULT_TRACKER_PAGE_SIZE)
            .min(MAX_TRACKER_PAGE_SIZE)
    }
}

/// Longest accepted `target` or `external_id`.
pub const MAX_TRACKER_REFERENCE_LENGTH: usize = 512;

/// Query for listing the issues of one repository or project.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ListTrackerIssuesQuery {
    /// Repository or project to read, as returned by discovery.
    pub target: String,
    /// Restrict to one normalized state; absent means every state.
    #[serde(default)]
    pub state: Option<TrackerState>,
    /// Maximum items to return; the server applies a default and a cap.
    #[serde(default)]
    pub limit: Option<u32>,
    /// Cursor returned by a previous page.
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListTrackerIssuesQuery {
    /// Returns the pagination controls of this query.
    pub fn page(&self) -> TrackerPageRequest {
        TrackerPageRequest {
            limit: self.limit,
            cursor: self.cursor.clone(),
        }
    }
}

/// Query for reading one issue.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GetTrackerIssueQuery {
    /// Canonical provider identifier, such as `owner/repo#42`.
    pub external_id: String,
}

/// Verifies a repository or project reference before it reaches a tracker.
pub fn validate_tracker_target(target: &str) -> Result<(), ValidationError> {
    validate_tracker_reference("target", target)
}

/// Verifies an issue reference before it reaches a tracker.
pub fn validate_tracker_external_id(external_id: &str) -> Result<(), ValidationError> {
    validate_tracker_reference("external_id", external_id)
}

fn validate_tracker_reference(field: &'static str, value: &str) -> Result<(), ValidationError> {
    validate_required(field, value)?;
    if value.len() > MAX_TRACKER_REFERENCE_LENGTH {
        return Err(ValidationError::TooLong {
            field,
            max: MAX_TRACKER_REFERENCE_LENGTH,
        });
    }

    Ok(())
}

/// Content for an issue that Magentos creates in a tracker.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NewTrackerIssue {
    /// Issue title or summary.
    pub title: String,
    /// Plain-text issue body.
    #[serde(default)]
    pub description: String,
}

/// `POST /v1/connections/{connection_id}/issues`: an issue to open in a
/// tracker, for a task that mirrors it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateTrackerIssueRequest {
    /// Where to open it, as discovery names it: `owner/repo` on GitHub.
    pub target: String,
    /// Issue title or summary.
    pub title: String,
    /// Plain-text issue body; empty when absent.
    #[serde(default)]
    pub description: String,
}

impl CreateTrackerIssueRequest {
    /// The issue's content, without where it goes.
    pub fn issue(&self) -> NewTrackerIssue {
        NewTrackerIssue {
            title: self.title.clone(),
            description: self.description.clone(),
        }
    }
}

/// Verifies an issue to open in a tracker: its target and its content.
pub fn validate_create_tracker_issue(
    request: &CreateTrackerIssueRequest,
) -> Result<(), ValidationError> {
    validate_tracker_target(&request.target)?;
    validate_new_tracker_issue(&request.issue())
}

/// Verifies pagination controls before they reach a tracker.
pub fn validate_tracker_page(request: &TrackerPageRequest) -> Result<(), ValidationError> {
    validate_list_limit(request.limit)?;
    if let Some(cursor) = request.cursor.as_deref() {
        validate_required("cursor", cursor)?;
        if cursor.len() > MAX_TRACKER_CURSOR_LENGTH {
            return Err(ValidationError::TooLong {
                field: "cursor",
                max: MAX_TRACKER_CURSOR_LENGTH,
            });
        }
    }

    Ok(())
}

/// Verifies the content of an issue about to be created in a tracker.
pub fn validate_new_tracker_issue(issue: &NewTrackerIssue) -> Result<(), ValidationError> {
    validate_required("title", &issue.title)?;
    if issue.title.chars().count() > MAX_TRACKER_TITLE_LENGTH {
        return Err(ValidationError::TooLong {
            field: "title",
            max: MAX_TRACKER_TITLE_LENGTH,
        });
    }
    if issue.description.chars().count() > MAX_TRACKER_DESCRIPTION_LENGTH {
        return Err(ValidationError::TooLong {
            field: "description",
            max: MAX_TRACKER_DESCRIPTION_LENGTH,
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        CreateTrackerIssueRequest, MAX_TRACKER_CURSOR_LENGTH, MAX_TRACKER_DESCRIPTION_LENGTH,
        MAX_TRACKER_PAGE_SIZE, MAX_TRACKER_TITLE_LENGTH, NewTrackerIssue, TrackerPageRequest,
        TrackerState, validate_create_tracker_issue, validate_new_tracker_issue,
        validate_tracker_page,
    };
    use crate::ValidationError;

    #[test]
    fn page_size_defaults_and_is_capped() {
        assert_eq!(TrackerPageRequest::default().effective_limit(), 30);
        let huge = TrackerPageRequest {
            limit: Some(10_000),
            cursor: None,
        };
        assert_eq!(huge.effective_limit(), MAX_TRACKER_PAGE_SIZE);
    }

    #[test]
    fn page_requests_reject_zero_limits_and_bad_cursors() {
        let zero = TrackerPageRequest {
            limit: Some(0),
            cursor: None,
        };
        assert_eq!(
            validate_tracker_page(&zero),
            Err(ValidationError::InvalidListLimit)
        );

        let blank = TrackerPageRequest {
            limit: None,
            cursor: Some("  ".to_owned()),
        };
        assert_eq!(
            validate_tracker_page(&blank),
            Err(ValidationError::Required("cursor"))
        );

        let long = TrackerPageRequest {
            limit: None,
            cursor: Some("x".repeat(MAX_TRACKER_CURSOR_LENGTH + 1)),
        };
        assert_eq!(
            validate_tracker_page(&long),
            Err(ValidationError::TooLong {
                field: "cursor",
                max: MAX_TRACKER_CURSOR_LENGTH,
            })
        );

        let fine = TrackerPageRequest {
            limit: Some(5),
            cursor: Some("abc".to_owned()),
        };
        assert_eq!(validate_tracker_page(&fine), Ok(()));
    }

    #[test]
    fn new_issues_need_a_bounded_title() {
        let issue = |title: &str| NewTrackerIssue {
            title: title.to_owned(),
            description: String::new(),
        };
        assert_eq!(validate_new_tracker_issue(&issue("Fix login")), Ok(()));
        assert_eq!(
            validate_new_tracker_issue(&issue("   ")),
            Err(ValidationError::Required("title"))
        );
        assert_eq!(
            validate_new_tracker_issue(&issue(&"t".repeat(MAX_TRACKER_TITLE_LENGTH + 1))),
            Err(ValidationError::TooLong {
                field: "title",
                max: MAX_TRACKER_TITLE_LENGTH,
            })
        );
    }

    #[test]
    fn references_are_required_and_bounded() {
        use super::{
            MAX_TRACKER_REFERENCE_LENGTH, validate_tracker_external_id, validate_tracker_target,
        };

        assert_eq!(validate_tracker_target("acme/app"), Ok(()));
        assert_eq!(validate_tracker_external_id("acme/app#1"), Ok(()));
        assert_eq!(
            validate_tracker_target(" "),
            Err(ValidationError::Required("target"))
        );
        assert_eq!(
            validate_tracker_external_id(&"x".repeat(MAX_TRACKER_REFERENCE_LENGTH + 1)),
            Err(ValidationError::TooLong {
                field: "external_id",
                max: MAX_TRACKER_REFERENCE_LENGTH,
            })
        );
    }

    #[test]
    fn issue_queries_carry_their_page_controls() {
        use super::ListTrackerIssuesQuery;

        let query: ListTrackerIssuesQuery =
            serde_json::from_value(serde_json::json!({"target": "acme/app", "limit": 5})).unwrap();

        assert_eq!(query.state, None);
        assert_eq!(query.page().limit, Some(5));
        assert_eq!(query.page().cursor, None);
    }

    #[test]
    fn tracker_states_use_snake_case_on_the_wire() {
        assert_eq!(
            serde_json::to_string(&TrackerState::InProgress).unwrap(),
            "\"in_progress\""
        );
    }

    #[test]
    fn an_issue_to_open_needs_a_target_a_title_and_a_bounded_body() {
        let request = |target: &str, title: &str, description: String| CreateTrackerIssueRequest {
            target: target.to_owned(),
            title: title.to_owned(),
            description,
        };
        assert_eq!(
            validate_create_tracker_issue(&request("acme/app", "Fix it", String::new())),
            Ok(())
        );
        assert_eq!(
            validate_create_tracker_issue(&request(" ", "Fix it", String::new())),
            Err(ValidationError::Required("target"))
        );
        assert_eq!(
            validate_create_tracker_issue(&request("acme/app", "", String::new())),
            Err(ValidationError::Required("title"))
        );
        assert_eq!(
            validate_create_tracker_issue(&request(
                "acme/app",
                "Fix it",
                "x".repeat(MAX_TRACKER_DESCRIPTION_LENGTH)
            )),
            Ok(())
        );
        assert_eq!(
            validate_create_tracker_issue(&request(
                "acme/app",
                "Fix it",
                "x".repeat(MAX_TRACKER_DESCRIPTION_LENGTH + 1)
            )),
            Err(ValidationError::TooLong {
                field: "description",
                max: MAX_TRACKER_DESCRIPTION_LENGTH,
            })
        );
    }
}
