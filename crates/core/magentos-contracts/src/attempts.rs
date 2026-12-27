//! Watching attempts while they run: what a runner reports about the lease it
//! holds, and what viewers read back (`docs/adr/0007`).
//!
//! All of it is *reported*: runners are untrusted, so it is shown to people
//! and decides nothing.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{AgentId, ProjectId, TaskId, UserId, ValidationError};

/// Longest output line, in bytes.
pub const MAX_OUTPUT_LINE_BYTES: usize = 8 * 1024;
/// Most output, in bytes, one report may carry.
pub const MAX_REPORT_OUTPUT_BYTES: usize = 256 * 1024;
/// Most lines one report may carry.
pub const MAX_REPORT_LINES: usize = 500;
/// Most output, in bytes, kept for one attempt; later lines are dropped.
pub const MAX_ATTEMPT_OUTPUT_BYTES: i64 = 10 * 1024 * 1024;
/// Most lines one page of output holds.
pub const MAX_OUTPUT_PAGE: u32 = 1000;

/// Server-sent event carrying an [`AttemptOutputPage`].
pub const ATTEMPT_OUTPUT_EVENT: &str = "io.magentos.attempt.output.v1";
/// Server-sent event carrying an [`AttemptActivityList`].
pub const ATTEMPT_ACTIVITY_EVENT: &str = "io.magentos.attempt.activity.v1";
/// An attempt counts as live this long after its last report.
pub const LIVE_ATTEMPT_SECONDS: u64 = 60;

/// What an attempt is busy with.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum LivePhase {
    /// Cloning, creating the worktree, reading secrets.
    Preparing,
    /// The harness is working.
    Harness,
    /// The agent asked a question and waits for a person's reply.
    Waiting,
    /// The repository's checks are running.
    Checks,
    /// Pushing and proposing.
    Publishing,
    /// The runner is done with it.
    Finished,
}

impl LivePhase {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Harness => "harness",
            Self::Waiting => "waiting",
            Self::Checks => "checks",
            Self::Publishing => "publishing",
            Self::Finished => "finished",
        }
    }

    /// The phase stored as `value`.
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Preparing,
            Self::Harness,
            Self::Waiting,
            Self::Checks,
            Self::Publishing,
            Self::Finished,
        ]
        .into_iter()
        .find(|phase| phase.as_str() == value)
    }
}

/// Where an output line came from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum OutputSource {
    /// The harness's standard output or error.
    Harness,
    /// A check's output.
    Check,
    /// The runner's own account of the session.
    Runner,
}

impl OutputSource {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Harness => "harness",
            Self::Check => "check",
            Self::Runner => "runner",
        }
    }

    /// The source stored as `value`.
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Harness, Self::Check, Self::Runner]
            .into_iter()
            .find(|source| source.as_str() == value)
    }
}

/// One line of an attempt's output.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct OutputLine {
    /// Its number in the attempt, from 1, given by the runner.
    #[cfg_attr(test, ts(type = "number"))]
    pub seq: i64,
    /// Where it came from.
    pub source: OutputSource,
    /// The line, redacted, without its newline.
    pub text: String,
    /// When the runner read it.
    pub at: DateTime<Utc>,
}

/// What the attempt is doing now.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ActivityReport {
    /// What it is busy with.
    pub phase: LivePhase,
    /// The harness round, from 0.
    #[serde(default)]
    pub round: u32,
    /// Model input tokens so far.
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number"))]
    pub input_tokens: u64,
    /// Model output tokens so far.
    #[serde(default)]
    #[cfg_attr(test, ts(type = "number"))]
    pub output_tokens: u64,
}

/// Longest message, in characters.
pub const MAX_MESSAGE_LENGTH: usize = 4000;

/// `POST /v1/tasks/{task_id}/messages`: something to tell the agent working
/// on the attempt. It reaches the model as text and grants nothing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SendMessageRequest {
    /// The attempt's lease epoch, so a message cannot reach a later agent.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// The message.
    pub body: String,
}

/// What a person asks of an attempt in flight.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "command")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ControlCommand {
    /// Stop between modules until resumed.
    Pause,
    /// Go on after a pause.
    Resume,
    /// Let the attempt pass the gate before `module`.
    Approve {
        /// The module whose gate it is.
        module: String,
    },
    /// Refuse the gate before `module`: the attempt releases the task.
    Reject {
        /// The module whose gate it is.
        module: String,
    },
    /// Replace the loop the attempt runs from its next module on. The new
    /// loop must be valid and keep every gate of the pinned one.
    EditLoop {
        /// The new loop document.
        #[cfg_attr(test, ts(type = "import('./serde_json/JsonValue').JsonValue"))]
        document: serde_json::Value,
    },
}

/// `POST /v1/tasks/{task_id}/control`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ControlRequest {
    /// The attempt's lease epoch, so a command cannot reach a later agent.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// What to do.
    #[serde(flatten)]
    pub command: ControlCommand,
}

/// What starts the line of output that holds a [`LoopEvent`].
pub const LOOP_LINE_PREFIX: &str = "@loop ";

/// A step of an attempt's loop, as the runner reports it in the output (a
/// `runner` line that starts with [`LOOP_LINE_PREFIX`] and holds this JSON).
/// The console draws the attempt's timeline from them; `tasks tail` shows them
/// as the lines they are.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "event")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum LoopEvent {
    /// The loop the attempt runs, and why.
    LoopSelected {
        /// The loop's name.
        name: String,
        /// The revision of its document; 0 for a built-in loop.
        #[cfg_attr(test, ts(type = "number"))]
        revision: i64,
        /// Why this loop and not another.
        reasons: Vec<String>,
    },
    /// A module starts, in round `round` (from 1).
    ModuleStarted {
        /// The module's id.
        module: String,
        /// The round of the attempt.
        round: u32,
    },
    /// A module ended.
    ModuleEnded {
        /// The module's id.
        module: String,
        /// Whether it did its work.
        ok: bool,
    },
    /// A check ran.
    CheckResult {
        /// The check's name.
        name: String,
        /// Whether it passed.
        passed: bool,
    },
    /// The attempt waits before a module: paused, or at a gate.
    Waiting {
        /// The module it is about to run.
        module: String,
        /// `paused` or `gate`.
        reason: String,
    },
    /// The attempt goes on after waiting.
    Resumed {
        /// The module it runs next.
        module: String,
    },
    /// The loop was edited and the attempt took it in.
    LoopChanged {
        /// The control revision it took in.
        #[cfg_attr(test, ts(type = "number"))]
        revision: i64,
    },
}

impl LoopEvent {
    /// The line of output that reports it.
    pub fn to_line(&self) -> String {
        format!(
            "{LOOP_LINE_PREFIX}{}",
            serde_json::to_string(self).unwrap_or_default()
        )
    }

    /// The event a line of output reports, if it reports one.
    pub fn from_line(line: &str) -> Option<Self> {
        serde_json::from_str(line.strip_prefix(LOOP_LINE_PREFIX)?).ok()
    }
}

/// Where a message stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum MessageState {
    /// Waiting for the runner.
    Queued,
    /// The runner passed it to the model.
    Delivered,
    /// The attempt ended first.
    Undelivered,
}

/// A message sent to an attempt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptMessage {
    /// Its identifier.
    pub id: uuid::Uuid,
    /// The task.
    pub task_id: TaskId,
    /// The attempt's lease epoch.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// Who sent it; absent for the operator token.
    pub author_id: Option<UserId>,
    /// The message.
    pub body: String,
    /// When it was sent.
    pub created_at: DateTime<Utc>,
    /// Where it stands.
    pub state: MessageState,
}

/// `GET /v1/tasks/{task_id}/messages`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptMessageList {
    /// Oldest first.
    pub messages: Vec<AttemptMessage>,
}

/// Verifies a message: not blank, not too long, and no NUL.
pub fn validate_send_message(request: &SendMessageRequest) -> Result<(), ValidationError> {
    if request.body.trim().is_empty()
        || request.body.chars().count() > MAX_MESSAGE_LENGTH
        || request.body.contains('\0')
        || request.lease_epoch <= 0
    {
        return Err(ValidationError::InvalidAttemptReport(
            "a message is 1 to 4000 characters, for a lease epoch above zero",
        ));
    }
    Ok(())
}

/// `POST /v1/tasks/{task_id}/reports`: sent by the holder of the lease. It
/// takes no idempotency key: lines are stored once per number.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportAttemptRequest {
    /// The fencing epoch of the lease.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// What the attempt is doing.
    pub activity: ActivityReport,
    /// Output since the last report, oldest first.
    #[serde(default)]
    pub lines: Vec<OutputLine>,
    /// Messages the runner passed to the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delivered: Vec<uuid::Uuid>,
}

/// The answer to a report.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReportAttemptResponse {
    /// The attempt reached its output limit: sending more lines is useless.
    pub truncated: bool,
}

/// What one attempt is doing, as viewers read it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptActivity {
    /// The task.
    pub task_id: TaskId,
    /// The lease epoch.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// The agent that holds or held the lease.
    pub agent_id: AgentId,
    /// The task's project.
    pub project_id: ProjectId,
    /// What the runner last said.
    #[serde(flatten)]
    pub activity: ActivityReport,
    /// Whether output was dropped for being over the limit.
    pub truncated: bool,
    /// When a line last arrived.
    pub last_output_at: Option<DateTime<Utc>>,
    /// When the runner last reported.
    pub updated_at: DateTime<Utc>,
}

/// A page of an attempt's output.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptOutputPage {
    /// The attempt the lines belong to; 0 when the task has had none.
    #[cfg_attr(test, ts(type = "number"))]
    pub lease_epoch: i64,
    /// Lines in order.
    pub lines: Vec<OutputLine>,
    /// Ask for lines after this number to continue.
    #[cfg_attr(test, ts(type = "number"))]
    pub next: i64,
}

/// Which output of a task to read.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptOutputQuery {
    /// The attempt's lease epoch; the latest attempt when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "number | null"))]
    pub epoch: Option<i64>,
    /// Only lines after this number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(type = "number | null"))]
    pub after: Option<i64>,
    /// Most lines in a page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// The live attempts the caller may see.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AttemptActivityList {
    /// Most recently reported first.
    pub attempts: Vec<AttemptActivity>,
}

/// Verifies a query: no negative number, and a page of a sensible size.
pub fn validate_attempt_output_query(query: &AttemptOutputQuery) -> Result<(), ValidationError> {
    let negative = |value: Option<i64>| value.is_some_and(|value| value < 0);
    if negative(query.epoch)
        || negative(query.after)
        || query
            .limit
            .is_some_and(|limit| limit == 0 || limit > MAX_OUTPUT_PAGE)
    {
        return Err(ValidationError::InvalidAttemptReport(
            "epoch and after are not negative, and limit is 1 to 1000",
        ));
    }
    Ok(())
}

/// Verifies a report: numbers from 1 and rising, and every limit held.
pub fn validate_report_attempt(request: &ReportAttemptRequest) -> Result<(), ValidationError> {
    let refuse = |why| Err(ValidationError::InvalidAttemptReport(why));
    if request.lines.len() > MAX_REPORT_LINES {
        return refuse("a report holds at most 500 lines");
    }
    let mut previous = 0;
    let mut bytes = 0;
    for line in &request.lines {
        if line.seq <= previous {
            return refuse("line numbers start at 1 and rise");
        }
        previous = line.seq;
        if line.text.len() > MAX_OUTPUT_LINE_BYTES {
            return refuse("an output line holds at most 8192 bytes");
        }
        // PostgreSQL text cannot hold it.
        if line.text.contains('\0') {
            return refuse("an output line holds no NUL character");
        }
        bytes += line.text.len();
    }
    if bytes > MAX_REPORT_OUTPUT_BYTES {
        return refuse("a report holds at most 256 KiB of output");
    }
    let activity = request.activity;
    if i32::try_from(activity.round).is_err()
        || i64::try_from(activity.input_tokens).is_err()
        || i64::try_from(activity.output_tokens).is_err()
    {
        return refuse("a count is out of range");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_event_survives_its_line() {
        let event = LoopEvent::Waiting {
            module: "verify".to_owned(),
            reason: "gate".to_owned(),
        };
        let line = event.to_line();
        assert!(line.starts_with(LOOP_LINE_PREFIX));
        assert_eq!(LoopEvent::from_line(&line), Some(event));
        assert_eq!(LoopEvent::from_line("cargo test"), None);
    }

    fn report(lines: Vec<(i64, String)>) -> ReportAttemptRequest {
        ReportAttemptRequest {
            lease_epoch: 1,
            activity: ActivityReport {
                phase: LivePhase::Harness,
                round: 0,
                input_tokens: 0,
                output_tokens: 0,
            },
            lines: lines
                .into_iter()
                .map(|(seq, text)| OutputLine {
                    seq,
                    source: OutputSource::Harness,
                    text,
                    at: DateTime::<Utc>::UNIX_EPOCH,
                })
                .collect(),
            delivered: Vec::new(),
        }
    }

    #[test]
    fn reports_are_held_to_their_limits() {
        let line = |seq| (seq, "ok".to_owned());
        assert!(validate_report_attempt(&report(vec![line(1), line(3)])).is_ok());
        for lines in [
            vec![line(0)],
            vec![line(2), line(2)],
            vec![(1, "a".repeat(MAX_OUTPUT_LINE_BYTES + 1))],
            vec![(1, "a\0b".to_owned())],
            (1..=501).map(line).collect(),
            (1..=33)
                .map(|seq| (seq, "a".repeat(MAX_OUTPUT_LINE_BYTES)))
                .collect(),
        ] {
            assert!(validate_report_attempt(&report(lines)).is_err());
        }
    }
}
