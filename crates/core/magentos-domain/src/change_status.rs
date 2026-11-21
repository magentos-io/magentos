//! Lifecycle of a change proposed against a task's Git baseline.

use std::fmt;

use crate::DomainError;

/// Lifecycle state of a proposed change.
///
/// A change is the immutable pair of a base and a result commit. Only its state
/// moves; the path is `proposed → validating → validated → integrated`, and an
/// open change can leave it early as `stale` or `rejected`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeStatus {
    /// The agent published a result commit; nothing has been checked yet.
    Proposed,
    /// An integration candidate exists and its evidence is being observed.
    Validating,
    /// Evidence and policy are satisfied for the current result commit.
    Validated,
    /// The result was accepted into the target ref.
    Integrated,
    /// The base moved, the result conflicts, or the result commit changed.
    Stale,
    /// Policy or a reviewer refused the change.
    Rejected,
}

impl ChangeStatus {
    /// Every state, in lifecycle order.
    pub const ALL: [Self; 6] = [
        Self::Proposed,
        Self::Validating,
        Self::Validated,
        Self::Integrated,
        Self::Stale,
        Self::Rejected,
    ];

    /// Returns the stable persisted representation of this state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Validating => "validating",
            Self::Validated => "validated",
            Self::Integrated => "integrated",
            Self::Stale => "stale",
            Self::Rejected => "rejected",
        }
    }

    /// Parses a persisted change status while rejecting unknown values.
    pub fn parse(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == value)
            .ok_or_else(|| DomainError::UnknownChangeStatus(value.to_owned()))
    }

    /// Returns whether the change can still reach the target ref.
    ///
    /// A task has at most one open change at a time.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Proposed | Self::Validating | Self::Validated)
    }

    /// Returns whether no further transition is possible.
    pub fn is_terminal(self) -> bool {
        !self.is_open()
    }

    /// Returns whether a change in this state may move to `next`.
    ///
    /// `validated → validating` is allowed because evidence can be invalidated
    /// by a policy change after it was accepted.
    pub fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Proposed, Self::Validating)
                | (Self::Validating, Self::Validated)
                | (Self::Validated, Self::Validating | Self::Integrated)
                | (
                    Self::Proposed | Self::Validating | Self::Validated,
                    Self::Stale | Self::Rejected
                )
        )
    }

    /// Returns `next` if the transition is allowed.
    pub fn transition(self, next: Self) -> Result<Self, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidChangeTransition {
                from: self,
                to: next,
            })
        }
    }
}

impl fmt::Display for ChangeStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::ChangeStatus::{self, Integrated, Proposed, Rejected, Stale, Validated, Validating};
    use crate::DomainError;

    const ALLOWED: [(ChangeStatus, ChangeStatus); 10] = [
        (Proposed, Validating),
        (Proposed, Stale),
        (Proposed, Rejected),
        (Validating, Validated),
        (Validating, Stale),
        (Validating, Rejected),
        (Validated, Validating),
        (Validated, Integrated),
        (Validated, Stale),
        (Validated, Rejected),
    ];

    #[test]
    fn exactly_the_documented_transitions_are_allowed() {
        for from in ChangeStatus::ALL {
            for to in ChangeStatus::ALL {
                let expected = ALLOWED.contains(&(from, to));
                assert_eq!(
                    from.can_transition_to(to),
                    expected,
                    "{from} -> {to} should be {}",
                    if expected { "allowed" } else { "refused" },
                );
            }
        }
    }

    #[test]
    fn terminal_states_allow_no_transition() {
        for from in [Integrated, Stale, Rejected] {
            assert!(from.is_terminal());
            assert!(!from.is_open());
            for to in ChangeStatus::ALL {
                assert!(!from.can_transition_to(to), "{from} -> {to}");
            }
        }
    }

    #[test]
    fn open_states_are_exactly_the_non_terminal_ones() {
        for status in [Proposed, Validating, Validated] {
            assert!(status.is_open());
            assert!(!status.is_terminal());
        }
    }

    #[test]
    fn a_state_never_transitions_to_itself() {
        for status in ChangeStatus::ALL {
            assert!(!status.can_transition_to(status));
        }
    }

    #[test]
    fn integration_requires_validation() {
        assert!(!Proposed.can_transition_to(Integrated));
        assert!(!Validating.can_transition_to(Integrated));
        assert!(Validated.can_transition_to(Integrated));
    }

    #[test]
    fn transition_returns_the_new_state_or_names_both_states() {
        assert_eq!(Proposed.transition(Validating).unwrap(), Validating);

        let error = Integrated.transition(Proposed).unwrap_err();
        assert!(matches!(
            error,
            DomainError::InvalidChangeTransition {
                from: Integrated,
                to: Proposed
            }
        ));
        assert_eq!(
            error.to_string(),
            "a change cannot move from integrated to proposed"
        );
    }

    #[test]
    fn persisted_names_round_trip_and_are_unique() {
        let mut names = Vec::new();
        for status in ChangeStatus::ALL {
            assert_eq!(ChangeStatus::parse(status.as_str()).unwrap(), status);
            names.push(status.as_str());
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ChangeStatus::ALL.len());
    }

    #[test]
    fn unknown_persisted_names_are_rejected() {
        for name in ["", "Proposed", "merged", "change_proposed"] {
            assert!(matches!(
                ChangeStatus::parse(name),
                Err(DomainError::UnknownChangeStatus(value)) if value == name
            ));
        }
    }
}
