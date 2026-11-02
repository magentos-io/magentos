//! Domain state machines and invariants independent of transports and storage.

use thiserror::Error;

/// Lifecycle state of a logical unit of development work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskStatus {
    /// Dependencies are satisfied and the task can be claimed.
    Ready,
    /// An agent currently holds a task lease.
    Claimed,
    /// An assigned run is executing.
    Running,
    /// An explicit dependency or resource prevents progress.
    Blocked,
    /// A result was published and awaits integration or review.
    ChangeProposed,
    /// Completion policy has been satisfied.
    Completed,
    /// Retry policy is exhausted or the task reached a terminal failure.
    Failed,
}

impl TaskStatus {
    /// Returns the stable persisted representation of this state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Claimed => "claimed",
            Self::Running => "running",
            Self::Blocked => "blocked",
            Self::ChangeProposed => "change_proposed",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    /// Parses a persisted task status while rejecting unknown values.
    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "ready" => Ok(Self::Ready),
            "claimed" => Ok(Self::Claimed),
            "running" => Ok(Self::Running),
            "blocked" => Ok(Self::Blocked),
            "change_proposed" => Ok(Self::ChangeProposed),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            _ => Err(DomainError::UnknownTaskStatus(value.to_owned())),
        }
    }

    /// Returns whether a task can receive a new lease.
    ///
    /// A claimed task can be claimed again only after storage verifies that its
    /// existing lease has expired or belongs to the idempotent caller.
    pub fn can_claim(self) -> bool {
        matches!(self, Self::Ready | Self::Claimed)
    }
}

#[derive(Debug, Error)]
pub enum DomainError {
    /// A database value does not map to a supported task lifecycle state.
    #[error("unknown task status: {0}")]
    UnknownTaskStatus(String),
}

#[cfg(test)]
mod tests {
    use super::TaskStatus;

    #[test]
    fn only_ready_or_claimed_tasks_can_be_claimed() {
        assert!(TaskStatus::Ready.can_claim());
        assert!(TaskStatus::Claimed.can_claim());
        assert!(!TaskStatus::Completed.can_claim());
    }
}
