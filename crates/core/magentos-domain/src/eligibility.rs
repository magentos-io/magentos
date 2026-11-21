//! Which ready task an agent may take next.
//!
//! A task is eligible for an agent when all of these hold:
//!
//! 1. it belongs to the agent's project;
//! 2. its status is one of [`TaskStatus::claimable`], and a claimed task's
//!    lease is missing or expired;
//! 3. every prerequisite is completed;
//! 4. it has attempts left;
//! 5. the agent's tags meet its requirements ([`requirements_met`]).
//!
//! Among eligible tasks, the next one is the highest priority, then the
//! oldest, then the lowest id: a stable order in which old tasks of equal
//! priority are not starved by newer ones. Storage applies the same rules in
//! SQL and must agree with these functions.
//!
//! [`TaskStatus::claimable`]: crate::TaskStatus::claimable

/// Prefix of a task tag that the claiming agent must carry.
pub const REQUIREMENT_TAG_PREFIX: &str = "requires.";

/// Returns whether `agent_tags` meet every requirement in `task_tags`.
///
/// A task tag whose key starts with [`REQUIREMENT_TAG_PREFIX`] needs an agent
/// tag with the same key and, when the task tag has a value, the same value.
/// Every other task tag is ignored. Tags are `(key, value)` pairs, the value
/// empty for a bare tag.
pub fn requirements_met(task_tags: &[(&str, &str)], agent_tags: &[(&str, &str)]) -> bool {
    task_tags
        .iter()
        .filter(|(key, _)| key.starts_with(REQUIREMENT_TAG_PREFIX))
        .all(|(key, value)| {
            agent_tags.iter().any(|(agent_key, agent_value)| {
                agent_key == key && (value.is_empty() || agent_value == value)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::requirements_met;

    #[test]
    fn a_task_without_requirements_suits_every_agent() {
        assert!(requirements_met(&[], &[]));
        assert!(requirements_met(&[("team", "core")], &[]));
    }

    #[test]
    fn a_bare_requirement_needs_the_key_with_any_value() {
        let task = [("requires.gpu", "")];
        assert!(requirements_met(&task, &[("requires.gpu", "")]));
        assert!(requirements_met(&task, &[("requires.gpu", "a100")]));
        assert!(!requirements_met(&task, &[]));
        assert!(!requirements_met(&task, &[("gpu", "")]));
    }

    #[test]
    fn a_valued_requirement_needs_the_same_value() {
        let task = [("requires.lang", "rust")];
        assert!(requirements_met(&task, &[("requires.lang", "rust")]));
        assert!(!requirements_met(&task, &[("requires.lang", "go")]));
        assert!(!requirements_met(&task, &[("requires.lang", "")]));
    }

    #[test]
    fn every_requirement_must_be_met() {
        let task = [("requires.lang", "rust"), ("requires.gpu", "")];
        assert!(requirements_met(
            &task,
            &[("requires.lang", "rust"), ("requires.gpu", "")]
        ));
        assert!(!requirements_met(&task, &[("requires.lang", "rust")]));
    }

    #[test]
    fn tags_outside_the_prefix_are_ignored() {
        let task = [("team", "core"), ("requires.lang", "rust")];
        assert!(requirements_met(&task, &[("requires.lang", "rust")]));
    }
}
