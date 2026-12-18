//! What sessions report while they work, for the terminal and, later, for a
//! console.

use std::{fmt, path::PathBuf, time::Duration};

use chrono::{DateTime, Utc};
use magentos_contracts::{ChangeId, RepositoryId, TaskId};

/// Something that happened in one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The session is ready to claim.
    Started {
        /// The harness it runs.
        harness: String,
    },
    /// The clone of a repository unused for too long was deleted.
    Pruned {
        /// The repository.
        repository_id: RepositoryId,
    },
    /// A lease left by an earlier run was released at startup.
    Recovered {
        /// The task.
        task_id: TaskId,
        /// Its epoch.
        epoch: i64,
    },
    /// No task is eligible; the session waits.
    Waiting {
        /// How long.
        wait: Duration,
    },
    /// A task was claimed.
    Claimed {
        /// The task.
        task_id: TaskId,
        /// Its title.
        title: String,
        /// The lease epoch.
        epoch: i64,
        /// How long the lease lasts.
        lease: Duration,
    },
    /// The lease was renewed.
    Renewed {
        /// The lease epoch.
        epoch: i64,
        /// How long it lasts from now.
        lease: Duration,
    },
    /// The task's container was started.
    ContainerStarted {
        /// Its name.
        name: String,
    },
    /// The harness was started; round 0 is the first, later ones fix checks.
    HarnessStarted {
        /// The round.
        round: u32,
    },
    /// The model asked the people watching a question; the harness waits
    /// for their reply.
    Asking {
        /// How long at most.
        wait: Duration,
    },
    /// A discussion's model proposed a ticket, which waits for a person.
    TicketProposed {
        /// Its title.
        title: String,
    },
    /// A message from a person reached the harness.
    Message {
        /// What it says.
        body: String,
    },
    /// The harness exited.
    HarnessExited {
        /// Its exit code, if it exited normally.
        code: Option<i32>,
    },
    /// Every check passed.
    ChecksPassed {
        /// How many ran.
        count: usize,
    },
    /// A check failed.
    CheckFailed {
        /// Its name.
        name: String,
    },
    /// The branch was pushed.
    Pushed {
        /// The branch.
        branch: String,
        /// The commit pushed.
        sha: String,
    },
    /// The change was proposed.
    Proposed {
        /// The change.
        change_id: ChangeId,
    },
    /// The task was given back.
    Released {
        /// The task.
        task_id: TaskId,
        /// Why.
        reason: String,
    },
    /// The lease was lost; the task is no longer this session's.
    LeaseLost {
        /// The task.
        task_id: TaskId,
    },
    /// A worktree was kept for inspection.
    Kept {
        /// Where.
        worktree: PathBuf,
    },
    /// The task's instructions were read; they head every prompt of it.
    Instructions {
        /// Each block as `name@version`, in the order of delivery.
        blocks: Vec<String>,
    },
    /// Something went wrong that the session survives.
    Warning {
        /// What.
        message: String,
    },
    /// The session stopped for good.
    Retired {
        /// Why.
        reason: String,
    },
}

impl SessionEvent {
    /// A one-word name of the event, for columns.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Started { .. } => "started",
            Self::Recovered { .. } => "recovered",
            Self::Pruned { .. } => "pruned",
            Self::Waiting { .. } => "waiting",
            Self::Claimed { .. } => "claimed",
            Self::Renewed { .. } => "renewed",
            Self::ContainerStarted { .. } => "container",
            Self::HarnessStarted { .. } => "harness",
            Self::HarnessExited { .. } => "exited",
            Self::Asking { .. } => "asking",
            Self::Message { .. } => "message",
            Self::TicketProposed { .. } => "ticket",
            Self::ChecksPassed { .. } => "checks",
            Self::CheckFailed { .. } => "check",
            Self::Pushed { .. } => "pushed",
            Self::Proposed { .. } => "proposed",
            Self::Released { .. } => "released",
            Self::LeaseLost { .. } => "lost",
            Self::Kept { .. } => "kept",
            Self::Instructions { .. } => "instructions",
            Self::Warning { .. } => "warning",
            Self::Retired { .. } => "retired",
        }
    }
}

impl fmt::Display for SessionEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started { harness } => write!(formatter, "runs {harness}"),
            Self::Pruned { repository_id } => {
                write!(formatter, "deleted the unused clone of {}", repository_id.0)
            }
            Self::Recovered { task_id, epoch } => {
                write!(
                    formatter,
                    "released {} e{epoch}, left by an earlier run",
                    task_id.0
                )
            }
            Self::Waiting { wait } => {
                write!(
                    formatter,
                    "no task ready, asking again in {} s",
                    wait.as_secs()
                )
            }
            Self::Claimed {
                task_id,
                title,
                epoch,
                lease,
            } => write!(
                formatter,
                "{} {title:?} e{epoch}, lease {} s",
                task_id.0,
                lease.as_secs()
            ),
            Self::Renewed { epoch, lease } => {
                write!(formatter, "e{epoch}, lease {} s", lease.as_secs())
            }
            Self::ContainerStarted { name } => write!(formatter, "{name}"),
            Self::Asking { wait } => write!(
                formatter,
                "asked a question, waits {} s at most for a reply",
                wait.as_secs()
            ),
            Self::Message { body } => formatter.write_str(body),
            Self::HarnessStarted { round: 0 } => write!(formatter, "started"),
            Self::HarnessStarted { round } => {
                write!(formatter, "started again to fix the checks ({round})")
            }
            Self::HarnessExited { code: Some(code) } => write!(formatter, "with code {code}"),
            Self::HarnessExited { code: None } => write!(formatter, "on a signal"),
            Self::TicketProposed { title } => write!(formatter, "proposed the ticket “{title}”"),
            Self::ChecksPassed { count } => write!(formatter, "{count} passed"),
            Self::CheckFailed { name } => write!(formatter, "{name} failed"),
            Self::Pushed { branch, sha } => {
                write!(formatter, "{branch} at {}", sha.get(..12).unwrap_or(sha))
            }
            Self::Proposed { change_id } => write!(formatter, "change {}", change_id.0),
            Self::Released { task_id, reason } => write!(formatter, "{}: {reason}", task_id.0),
            Self::LeaseLost { task_id } => write!(formatter, "{}: the lease is gone", task_id.0),
            Self::Kept { worktree } => write!(formatter, "worktree {}", worktree.display()),
            Self::Instructions { blocks } => write!(formatter, "{}", blocks.join(", ")),
            Self::Warning { message } | Self::Retired { reason: message } => {
                formatter.write_str(message)
            }
        }
    }
}

/// An event with who reported it and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// The agent's name.
    pub agent: String,
    /// When.
    pub at: DateTime<Utc>,
    /// What.
    pub event: SessionEvent,
}

impl Event {
    /// When it happened, as `HH:MM:SS` in the local time zone.
    pub fn local_time(&self) -> String {
        self.at
            .with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string()
    }
}

/// Where events go.
pub trait EventSink: Send + Sync {
    /// Receives one event.
    fn emit(&self, event: Event);
}
