//! What a task asks for and what earlier attempts at it taught: its
//! description and priority, the request that changes them, and the history a
//! new attempt reads.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    ChangeId, CreateTaskRequest, TaskKind, ValidationError, validate_git_sha, validate_required,
};

/// Longest task description, in characters: the size of a GitHub issue body.
pub const MAX_TASK_DESCRIPTION_LENGTH: usize = 65_536;
/// Most characters of a description a task list carries; `task_get` has it whole.
pub const TASK_LIST_DESCRIPTION_LENGTH: usize = 280;
/// How many levels of subtasks a task may have below it: a task, its
/// subtasks, and their subtasks. Deployments may lower it (see the `limits`
/// document), never raise it.
pub const MAX_SUBTASK_DEPTH: u32 = 2;
/// Lowest task priority.
pub const MIN_TASK_PRIORITY: i32 = -100;
/// Highest task priority.
pub const MAX_TASK_PRIORITY: i32 = 100;

/// Request for changing what a task asks for. Absent fields stay as they are.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UpdateTaskRequest {
    /// New concise work description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New full description; an empty string removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// New urgency, from -100 to 100; higher is more urgent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
}

/// Verifies a task description: at most [`MAX_TASK_DESCRIPTION_LENGTH`] characters.
pub fn validate_task_description(description: &str) -> Result<(), ValidationError> {
    if description.chars().count() > MAX_TASK_DESCRIPTION_LENGTH {
        return Err(ValidationError::TooLong {
            field: "description",
            max: MAX_TASK_DESCRIPTION_LENGTH,
        });
    }
    Ok(())
}

/// Verifies a task priority: from [`MIN_TASK_PRIORITY`] to [`MAX_TASK_PRIORITY`].
pub fn validate_task_priority(priority: i32) -> Result<(), ValidationError> {
    if !(MIN_TASK_PRIORITY..=MAX_TASK_PRIORITY).contains(&priority) {
        return Err(ValidationError::InvalidTaskPriority);
    }
    Ok(())
}

/// Verifies a task creation: a title, a full Git baseline, and a description
/// and priority within bounds.
pub fn validate_create_task(request: &CreateTaskRequest) -> Result<(), ValidationError> {
    validate_required("title", &request.title)?;
    validate_git_sha(&request.base_sha)?;
    if let Some(description) = &request.description {
        validate_task_description(description)?;
    }
    if let Some(priority) = request.priority {
        validate_task_priority(priority)?;
    }
    if let Some(link) = &request.external_link {
        validate_required("external_link.external_id", &link.external_id)?;
    }
    if request.kind == Some(TaskKind::Discussion) {
        if request.assigned_agent_id.is_none() {
            return Err(ValidationError::InvalidDiscussion(
                "a discussion needs assigned_agent_id: the agent you talk with",
            ));
        }
        if request.external_link.is_some() {
            return Err(ValidationError::InvalidDiscussion(
                "a discussion cannot mirror an issue: its accepted ticket does",
            ));
        }
    }
    Ok(())
}

/// Verifies a task update: at least one field, each valid.
pub fn validate_update_task(request: &UpdateTaskRequest) -> Result<(), ValidationError> {
    if request.title.is_none() && request.description.is_none() && request.priority.is_none() {
        return Err(ValidationError::Required("title, description, or priority"));
    }
    if let Some(title) = &request.title {
        validate_required("title", title)?;
    }
    if let Some(description) = &request.description {
        validate_task_description(description)?;
    }
    if let Some(priority) = request.priority {
        validate_task_priority(priority)?;
    }
    Ok(())
}

/// One earlier or current attempt at a task: a change an agent proposed, and
/// what became of it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskAttemptResponse {
    /// The change.
    pub change_id: ChangeId,
    /// Fencing epoch it was proposed under.
    pub lease_epoch: i64,
    /// Model the proposer declared when it claimed the task.
    pub agent_model: Option<String>,
    /// Branch that carried the result.
    pub branch: String,
    /// Result commit.
    pub result_sha: String,
    /// Change lifecycle state: `stale` and `rejected` say it did not land.
    pub status: String,
    /// When the change was proposed.
    pub created_at: DateTime<Utc>,
    /// Why the change left the path early, such as which check failed.
    pub outcome: Option<String>,
    /// Checks on the result commit that completed without passing.
    pub failed_checks: Vec<FailedCheckResponse>,
    /// Notes the operators wrote when they rejected the change, oldest first.
    pub rejection_notes: Vec<String>,
}

/// A check that completed on a result commit without passing.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct FailedCheckResponse {
    /// Name of the check, such as `test`.
    pub name: String,
    /// `failure`, `timed_out`, `cancelled`, `action_required`, `stale`, or `unknown`.
    pub conclusion: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_priority_stays_between_minus_and_plus_one_hundred() {
        for valid in [MIN_TASK_PRIORITY, 0, MAX_TASK_PRIORITY] {
            assert_eq!(validate_task_priority(valid), Ok(()), "{valid}");
        }
        for invalid in [MIN_TASK_PRIORITY - 1, MAX_TASK_PRIORITY + 1, i32::MIN] {
            assert_eq!(
                validate_task_priority(invalid),
                Err(ValidationError::InvalidTaskPriority),
                "{invalid}"
            );
        }
    }

    #[test]
    fn a_description_holds_one_issue_body_counted_in_characters() {
        let longest = "é".repeat(MAX_TASK_DESCRIPTION_LENGTH);
        assert_eq!(validate_task_description(&longest), Ok(()));
        assert!(matches!(
            validate_task_description(&format!("{longest}x")),
            Err(ValidationError::TooLong {
                field: "description",
                ..
            })
        ));
    }

    #[test]
    fn an_update_needs_one_valid_field_and_refuses_unknown_ones() {
        assert_eq!(
            validate_update_task(&UpdateTaskRequest::default()),
            Err(ValidationError::Required("title, description, or priority"))
        );
        let blank_title = UpdateTaskRequest {
            title: Some(" ".into()),
            ..UpdateTaskRequest::default()
        };
        assert_eq!(
            validate_update_task(&blank_title),
            Err(ValidationError::Required("title"))
        );
        let cleared = UpdateTaskRequest {
            description: Some(String::new()),
            ..UpdateTaskRequest::default()
        };
        assert_eq!(validate_update_task(&cleared), Ok(()));
        assert!(serde_json::from_str::<UpdateTaskRequest>(r#"{"priority":1,"x":1}"#).is_err());
    }

    #[test]
    fn a_creation_checks_its_description_and_priority() {
        let request = |priority| CreateTaskRequest {
            parent_task_id: None,
            assigned_agent_id: None,
            repository_id: crate::RepositoryId(uuid::Uuid::nil()),
            title: "Fix".into(),
            base_sha: "a".repeat(40),
            description: Some("Body".into()),
            priority: Some(priority),
            external_link: None,
            kind: None,
            environment: None,
        };
        assert_eq!(validate_create_task(&request(5)), Ok(()));
        assert_eq!(
            validate_create_task(&request(101)),
            Err(ValidationError::InvalidTaskPriority)
        );
    }

    #[test]
    fn a_discussion_names_its_agent_and_mirrors_no_issue() {
        let request = |agent: bool, link: bool| CreateTaskRequest {
            parent_task_id: None,
            assigned_agent_id: agent.then(|| crate::AgentId(uuid::Uuid::nil())),
            repository_id: crate::RepositoryId(uuid::Uuid::nil()),
            title: "Why does the clone fail?".into(),
            base_sha: "a".repeat(40),
            description: None,
            priority: None,
            external_link: link.then(|| crate::TaskExternalLinkRequest {
                connection_id: crate::ConnectionId(uuid::Uuid::nil()),
                external_id: "7".into(),
                url: None,
            }),
            kind: Some(TaskKind::Discussion),
            environment: None,
        };
        assert_eq!(validate_create_task(&request(true, false)), Ok(()));
        assert!(matches!(
            validate_create_task(&request(false, false)),
            Err(ValidationError::InvalidDiscussion(_))
        ));
        assert!(matches!(
            validate_create_task(&request(true, true)),
            Err(ValidationError::InvalidDiscussion(_))
        ));
        let work_for_anyone = CreateTaskRequest {
            parent_task_id: None,
            kind: Some(TaskKind::Work),
            ..request(false, false)
        };
        assert_eq!(validate_create_task(&work_for_anyone), Ok(()));
    }
}
