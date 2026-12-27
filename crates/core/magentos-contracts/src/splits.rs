//! Splitting a task into subtasks.
//!
//! A person with `io.magentos.task.create` on the task, or an agent whose duty
//! holds `io.magentos.task.split` and that holds the lease of a plan task under
//! it, splits a task into subtasks in one idempotent step. What a split may do
//! (depth, how many subtasks, how often) is the `limits` document's.

use serde::{Deserialize, Serialize};

use crate::{TaskId, TaskResponse, ValidationError, validate_required, validate_task_priority};

/// Most subtasks one split creates.
pub const MAX_SPLIT_SUBTASKS: usize = 100;
/// Event queued when a task is split.
pub const TASK_SPLIT: &str = "io.magentos.task.split.v1";
/// Event queued when an agent proposes a split.
pub const TASK_SPLIT_PROPOSED: &str = "io.magentos.task.split_proposed.v1";
/// Event queued when a person answers a proposed split.
pub const TASK_SPLIT_PROPOSAL_ANSWERED: &str = "io.magentos.task.split_proposal_answered.v1";
/// Event queued when a split is refused.
pub const TASK_SPLIT_REFUSED: &str = "io.magentos.task.split_refused.v1";

/// Event queued when an attempt is given its loop, and why.
pub const TASK_LOOP_SELECTED: &str = "io.magentos.task.loop_selected.v1";

/// One subtask to create.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SubtaskSpec {
    /// Concise work description.
    pub title: String,
    /// What to do, in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Urgency; at most the parent's, which is also the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    /// Positions, in this list, of the earlier subtasks this one waits for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<Vec<u32>>"))]
    pub depends_on: Vec<u32>,
}

/// `POST /v1/tasks/{task_id}/split`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SplitTaskRequest {
    /// The subtasks, in order.
    pub subtasks: Vec<SubtaskSpec>,
    /// Why the task is split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Check the split against the limits and return it without creating
    /// anything.
    #[serde(default)]
    pub dry_run: bool,
    /// For an agent: the plan task whose lease it holds. It is the task being
    /// split or one of its subtasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning_task_id: Option<TaskId>,
    /// For an agent: the epoch of that lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_epoch: Option<i64>,
}

/// How a split stands against the limits.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SplitUsage {
    /// Subtasks the task has after the split, and its cap.
    pub children: u32,
    /// The cap on subtasks of one task.
    pub max_children: u32,
    /// Open tasks in the tree after the split.
    pub tree: u32,
    /// The cap on open tasks in a tree.
    pub max_tree: u32,
    /// Levels below the root after the split.
    pub depth: u32,
    /// The cap on levels.
    pub max_depth: u32,
    /// The revision of the `limits` document that applied, 0 for the built-in.
    pub limits_revision: i64,
}

/// What a split did, or would do.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SplitTaskResponse {
    /// The task, now with subtasks.
    pub parent: TaskResponse,
    /// The subtasks, in order. Empty in a dry run.
    pub children: Vec<TaskResponse>,
    /// Whether nothing was created.
    pub dry_run: bool,
    /// How the split stands against the limits.
    pub usage: SplitUsage,
    /// The proposal a person must answer before anything is created, when an
    /// agent split under limits that say `propose`. No subtask exists yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<uuid::Uuid>,
}

/// Where a proposed split stands.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum SplitProposalStatus {
    /// Waiting for a person.
    #[default]
    Pending,
    /// A person accepted it and the subtasks exist.
    Accepted,
    /// A person declined it.
    Rejected,
}

impl SplitProposalStatus {
    /// Its name in the database.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }

    /// Parses a stored status.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// A split an agent proposed, as the API reports it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SplitProposalResponse {
    /// The proposal.
    pub id: uuid::Uuid,
    /// The task it would split.
    pub task_id: TaskId,
    /// The plan task whose agent proposed it.
    pub planning_task_id: Option<TaskId>,
    /// The agent that proposed it.
    pub agent_id: crate::AgentId,
    /// The subtasks it would create, in order.
    pub subtasks: Vec<SubtaskSpec>,
    /// Why the agent proposed it.
    pub reason: Option<String>,
    /// Where it stands.
    pub status: SplitProposalStatus,
    /// When it was proposed.
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// When a person answered it.
    pub decided_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// Request for answering a proposed split.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AnswerSplitProposalRequest {
    /// Whether to create the subtasks.
    pub accept: bool,
}

/// The proposals of a task, newest first.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListSplitProposalsResponse {
    /// The proposals.
    pub proposals: Vec<SplitProposalResponse>,
}

/// Verifies a split request: subtasks with titles, priorities in range, and
/// dependencies on earlier ones only.
pub fn validate_split(request: &SplitTaskRequest) -> Result<(), ValidationError> {
    let bad = |message: &str| Err(ValidationError::InvalidSubtask(message.to_owned()));
    if request.subtasks.is_empty() {
        return bad("a split creates at least one subtask");
    }
    if request.subtasks.len() > MAX_SPLIT_SUBTASKS {
        return bad("a split creates at most 100 subtasks");
    }
    if request.planning_task_id.is_some() != request.lease_epoch.is_some() {
        return bad("planning_task_id and lease_epoch go together");
    }
    for (index, spec) in request.subtasks.iter().enumerate() {
        validate_required("title", &spec.title)?;
        if let Some(description) = &spec.description {
            crate::validate_task_description(description)?;
        }
        if let Some(priority) = spec.priority {
            validate_task_priority(priority)?;
        }
        for dependency in &spec.depends_on {
            if *dependency as usize >= index {
                return bad("a subtask waits only for subtasks listed before it");
            }
        }
    }
    crate::validate_reason(request.reason.as_deref())
        .map_err(|error| ValidationError::InvalidSubtask(error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(title: &str, depends_on: &[u32]) -> SubtaskSpec {
        SubtaskSpec {
            title: title.to_owned(),
            description: None,
            priority: None,
            depends_on: depends_on.to_vec(),
        }
    }

    fn request(subtasks: Vec<SubtaskSpec>) -> SplitTaskRequest {
        SplitTaskRequest {
            subtasks,
            reason: None,
            dry_run: false,
            planning_task_id: None,
            lease_epoch: None,
        }
    }

    #[test]
    fn a_split_needs_subtasks_that_wait_only_for_earlier_ones() {
        assert!(validate_split(&request(vec![spec("a", &[]), spec("b", &[0])])).is_ok());
        assert!(validate_split(&request(vec![])).is_err());
        assert!(validate_split(&request(vec![spec("a", &[0])])).is_err());
        assert!(validate_split(&request(vec![spec("a", &[]), spec("b", &[1])])).is_err());
        assert!(validate_split(&request(vec![spec(" ", &[])])).is_err());
    }

    #[test]
    fn an_agents_planning_task_and_epoch_go_together() {
        let mut r = request(vec![spec("a", &[])]);
        r.lease_epoch = Some(1);
        assert!(validate_split(&r).is_err());
    }
}

/// Event queued when a runner asks for a task to be split.
pub const TASK_SPLIT_REQUESTED: &str = "io.magentos.task.split_requested.v1";

/// `POST /v1/tasks/{task_id}/needs-split`: the holder of a task's lease says
/// the work is too big or has drifted, and a plan task is made for a planner.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct NeedsSplitRequest {
    /// The epoch of the lease the agent holds.
    pub lease_epoch: i64,
    /// What the runner saw, in a sentence.
    pub reason: String,
    /// Files the change touches.
    pub files: u32,
    /// Lines it adds and removes.
    pub lines: u32,
    /// Top-level directories it spreads over.
    pub top_level_dirs: u32,
}

/// What a needs-split request did.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct NeedsSplitResponse {
    /// The plan task made for a planner, or none when splitting is off and
    /// the work goes on.
    pub plan_task: Option<TaskResponse>,
}

/// `GET /v1/limits`: the limits that apply at a repository.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EffectiveLimitsResponse {
    /// The limits document, with the built-in values filled in.
    pub limits: serde_json::Value,
    /// The revision of the narrowest limits document that applied; 0 for the
    /// built-in limits.
    pub revision: i64,
}

/// Verifies a needs-split request.
pub fn validate_needs_split(request: &NeedsSplitRequest) -> Result<(), ValidationError> {
    validate_required("reason", &request.reason)?;
    if request.reason.chars().count() > 500 {
        return Err(ValidationError::InvalidSubtask(
            "the reason has at most 500 characters".to_owned(),
        ));
    }
    Ok(())
}
