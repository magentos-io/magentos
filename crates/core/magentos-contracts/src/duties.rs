//! Duties: what an agent does in a flow.
//!
//! An agent has one duty, set when it is registered and changed only by a
//! person. The duty decides which kinds of task it may take and which
//! capabilities it may use; both are a versioned document (the duty matrix, see
//! [`crate::DocumentKind::DutyMatrix`]) that each scope edits at runtime, so
//! the six duties below are only the defaults a deployment starts with, and a
//! scope may define more.

use crate::ValidationError;

/// Drives a flow: advances its steps and gathers their results. Read-only.
pub const DUTY_ORCHESTRATOR: &str = "orchestrator";
/// Proposes design options for a goal and asks a person where several are
/// viable. Read-only.
pub const DUTY_ARCHITECT: &str = "architect";
/// Sizes and orders a goal into subtasks. Read-only.
pub const DUTY_PLANNER: &str = "planner";
/// Changes the repository: takes work tasks and proposes changes. The duty an
/// agent has unless it is given another.
pub const DUTY_DEVELOPER: &str = "developer";
/// Runs the checks of a change and reports.
pub const DUTY_TESTER: &str = "tester";
/// Reads a change and approves or rejects it.
pub const DUTY_REVIEWER: &str = "reviewer";
/// Structures a goal into a feature brief. Read-only.
pub const DUTY_COMPOSER: &str = "composer";

/// The duties a deployment starts with.
pub const BUILT_IN_DUTIES: [&str; 7] = [
    DUTY_ORCHESTRATOR,
    DUTY_ARCHITECT,
    DUTY_PLANNER,
    DUTY_DEVELOPER,
    DUTY_TESTER,
    DUTY_REVIEWER,
    DUTY_COMPOSER,
];

/// The longest duty name.
pub const MAX_DUTY_LENGTH: usize = 64;

/// The duty of an agent that was given none.
pub fn default_duty() -> String {
    DUTY_DEVELOPER.to_owned()
}

/// Verifies a duty name: lower-case letters, digits, `-`, `_` and `.`,
/// starting with a letter or a digit.
pub fn validate_duty(duty: &str) -> Result<(), ValidationError> {
    let bad = |message: &str| Err(ValidationError::InvalidDuty(message.to_owned()));
    if duty.is_empty() || duty.len() > MAX_DUTY_LENGTH {
        return bad("a duty has 1 to 64 characters");
    }
    if !duty
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
        || !duty.starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        return bad("a duty holds lower-case letters, digits, `-`, `_` and `.`");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_duties_are_valid_names() {
        for duty in BUILT_IN_DUTIES {
            assert!(validate_duty(duty).is_ok(), "{duty}");
        }
        assert!(validate_duty("security-reviewer").is_ok());
        for bad in ["", "Planner", "-x", "a b", &"a".repeat(65)] {
            assert!(validate_duty(bad).is_err(), "{bad:?}");
        }
    }
}
