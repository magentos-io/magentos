//! Running a flow on a task (see `magentos_domain::flow`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{ScopeRef, TaskId, ValidationError, validate_document_name};

/// Event queued when a flow run starts.
pub const FLOW_STARTED: &str = "io.magentos.flow.started.v1";
/// Event queued when a run moves to another step.
pub const FLOW_STEP_ADVANCED: &str = "io.magentos.flow.step_advanced.v1";
/// Event queued when a run cannot go on: a step fails, or the flow is invalid
/// under the duty matrix as it stands.
pub const FLOW_BLOCKED: &str = "io.magentos.flow.blocked.v1";
/// Event queued when a run ends.
pub const FLOW_FINISHED: &str = "io.magentos.flow.finished.v1";

/// Where a run stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum FlowRunStatus {
    /// A step's task is being worked.
    Running,
    /// A person approves the next step.
    WaitingApproval,
    /// Every step is done.
    Completed,
    /// A step failed with nothing left to try, or the flow no longer fits
    /// the duty matrix; a person decides.
    Stopped,
}

impl FlowRunStatus {
    /// The stored name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::WaitingApproval => "waiting_approval",
            Self::Completed => "completed",
            Self::Stopped => "stopped",
        }
    }

    /// Parses the stored name.
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Running,
            Self::WaitingApproval,
            Self::Completed,
            Self::Stopped,
        ]
        .into_iter()
        .find(|status| status.as_str() == value)
    }
}

/// `POST /v1/tasks/{task_id}/flow`: runs a flow on a task.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct StartFlowRequest {
    /// The flow's name: a flow document of a scope above the task, or a
    /// built-in one.
    pub flow: String,
}

/// A flow run.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct FlowRunResponse {
    /// Its id.
    pub id: Uuid,
    /// The task it runs on.
    pub root_task_id: TaskId,
    /// The flow's name.
    pub flow: String,
    /// The scope the flow document came from; absent for a built-in flow.
    pub flow_scope: Option<ScopeRef>,
    /// The revision of that document the run pinned; 0 for a built-in flow.
    pub flow_revision: i64,
    /// The position of the current step.
    pub step: u32,
    /// The current step's id.
    pub step_id: String,
    /// Which try of the step this is.
    pub attempt: u32,
    /// Where it stands.
    pub status: FlowRunStatus,
    /// The task of the current step, once it has one.
    pub current_task_id: Option<TaskId>,
    /// When it started.
    pub created_at: DateTime<Utc>,
    /// When it last changed.
    pub updated_at: DateTime<Utc>,
}

/// Verifies a flow name.
pub fn validate_flow_name(name: &str) -> Result<(), ValidationError> {
    validate_document_name(name)
}

/// Event queued when a feature brief becomes tasks.
pub const FEATURE_MATERIALIZED: &str = "io.magentos.feature.materialized.v1";

/// `POST /v1/features/materialize`: turns an approved feature brief into a
/// root task with its subtasks, in one idempotent step.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MaterializeFeatureRequest {
    /// The repository the tasks are in.
    pub repository_id: crate::RepositoryId,
    /// The scope the brief is saved at: a scope that covers the repository.
    pub scope: ScopeRef,
    /// The brief's document name.
    pub name: String,
    /// The revision to materialize, which must be the latest and approved.
    pub revision: i64,
    /// The Git baseline of every task.
    pub base_sha: String,
}

/// What a materialized brief became.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MaterializeFeatureResponse {
    /// The root task, a container that completes with its subtasks.
    pub root: crate::TaskResponse,
    /// The subtasks, in the brief's order.
    pub children: Vec<crate::TaskResponse>,
    /// The revision of the brief that was used.
    pub brief_revision: i64,
    /// The revision of the limits that applied.
    pub limits_revision: i64,
}

/// `POST /v1/features/{name}/answer`: a person answers one decision of a
/// feature brief, which saves the brief's next revision.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AnswerDecisionRequest {
    /// The scope the brief is saved at.
    pub scope: ScopeRef,
    /// The decision's id.
    pub decision_id: String,
    /// The label of the option chosen; free text when the decision lists no
    /// options.
    pub choice: String,
    /// Why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// The revision the person read.
    pub expected_revision: i64,
}
