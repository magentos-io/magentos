//! What the server tells a runner without being asked (`docs/adr/0007`): a
//! snapshot of what concerns one agent, sent again whenever it changes.
//!
//! A signal is only a hint. The runner confirms it through `renew` and
//! `tasks/next`, which keep every rule.

use serde::{Deserialize, Serialize};

use crate::{AgentId, TaskId};

/// Server-sent event carrying [`AgentSignals`].
pub const AGENT_SIGNALS_EVENT: &str = "io.magentos.agent.signals.v1";

/// A lease the agent holds.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HeldLease {
    /// The task.
    pub task_id: TaskId,
    /// Its epoch.
    pub lease_epoch: i64,
}

/// What people decided about an attempt in flight (`POST /v1/tasks/{id}/control`).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptControl {
    /// The task.
    pub task_id: TaskId,
    /// The attempt's lease epoch.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// Whether the attempt is asked to stop between modules.
    pub paused: bool,
    /// The modules whose gates were approved.
    #[serde(default)]
    pub approved: Vec<String>,
    /// The modules whose gates were refused.
    #[serde(default)]
    pub rejected: Vec<String>,
    /// The loop that replaces the pinned one, once edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "import('./serde_json/JsonValue').JsonValue | null"))]
    pub edited_loop: Option<serde_json::Value>,
    /// Counts every command, so a runner can tell what it has applied.
    #[cfg_attr(test, ts(type = "number"))]
    pub revision: i64,
}

/// A message waiting for the agent's runner.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PendingMessage {
    /// Its identifier, sent back in a report once delivered.
    pub id: uuid::Uuid,
    /// The task.
    pub task_id: TaskId,
    /// The attempt's lease epoch.
    pub lease_epoch: i64,
    /// The message.
    pub body: String,
}

/// `GET /v1/agents/me/signals`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentSignals {
    /// The leases the agent holds now.
    pub held: Vec<HeldLease>,
    /// Changes when the ready tasks of the agent's project, or the tasks
    /// reserved for it, change; absent when there are none.
    pub ready_revision: Option<String>,
    /// Whether the agent is asked to claim no new task.
    pub draining: bool,
    /// Messages not yet delivered, for the leases held.
    #[serde(default)]
    pub messages: Vec<PendingMessage>,
    /// What people decided about the attempts the agent runs.
    #[serde(default)]
    pub controls: Vec<AttemptControl>,
}

/// What an agent can be asked to do.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum AgentCommand {
    /// Finish the current task and claim no other.
    Drain,
    /// Claim tasks again.
    Resume,
}

/// `POST /v1/agents/{agent_id}/commands`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AgentCommandRequest {
    /// What to do.
    pub command: AgentCommand,
}

/// Whether an agent is asked to claim no new task.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AgentDrain {
    /// The agent.
    pub agent_id: AgentId,
    /// Whether it drains.
    pub draining: bool,
}

/// `GET /v1/agent-drains`: the agents asked to drain.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AgentDrainList {
    /// The agents.
    pub agents: Vec<AgentId>,
}
