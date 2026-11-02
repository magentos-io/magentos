use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskStatus {
    Ready,
    Claimed,
    Running,
    Blocked,
    ChangeProposed,
    Completed,
    Failed,
}

impl TaskStatus {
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

    pub fn can_claim(self) -> bool {
        matches!(self, Self::Ready | Self::Claimed)
    }
}

#[derive(Debug, Error)]
pub enum DomainError {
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
