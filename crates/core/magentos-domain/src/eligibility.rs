//! Which ready task an agent may take next.
//!
//! A task is eligible for an agent when all of these hold:
//!
//! 1. it belongs to the agent's project;
//! 2. its status is one of [`TaskStatus::claimable`], and a claimed task's
//!    lease is missing or expired;
//! 3. every prerequisite is completed;
//! 4. it has attempts left;
//! 5. what the agent and its runner host offer meets the task's
//!    requirements ([`requirements_met`]), capacity included.
//!
//! Among eligible tasks, the next one is the highest priority, then the
//! oldest, then the lowest id: a stable order in which old tasks of equal
//! priority are not starved by newer ones. Storage selects the candidates in
//! SQL, in that order, and asks [`requirements_met`] about each.
//!
//! [`TaskStatus::claimable`]: crate::TaskStatus::claimable

use std::collections::BTreeMap;

use magentos_contracts::{CapabilityKey, CapabilityKind, Constraint, Quantity};

/// What an agent offers a task: its own capability tags, which an operator
/// set, over the facts its runner host reports, and the capacity still free
/// on the host.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Offer {
    facts: BTreeMap<CapabilityKey, String>,
    free: BTreeMap<String, Quantity>,
    agent: Option<String>,
}

impl Offer {
    /// The offer of an agent with tags `agent_tags` on a host reporting
    /// `host`, whose running tasks already hold `in_use`.
    pub fn new(
        agent_tags: &[(&str, &str)],
        host: &HostFacts,
        in_use: &BTreeMap<String, Quantity>,
    ) -> Self {
        let mut facts = BTreeMap::new();
        for (kind, reported) in [
            (CapabilityKind::Hardware, &host.hardware),
            (CapabilityKind::Capacity, &host.capacity),
            (CapabilityKind::Software, &host.software),
        ] {
            for (name, value) in reported {
                facts.insert(
                    CapabilityKey {
                        kind,
                        name: name.clone(),
                    },
                    value.clone(),
                );
            }
        }
        for (key, value) in agent_tags {
            if let Some(key) = CapabilityKey::offered_by(key) {
                facts.insert(key, (*value).to_owned());
            }
        }
        let free = facts
            .iter()
            .filter(|(key, _)| key.kind == CapabilityKind::Capacity)
            .filter_map(|(key, value)| {
                let total = Quantity::parse(value)?;
                let used = in_use.get(&key.name).copied().unwrap_or_default();
                Some((key.name.clone(), total.saturating_sub(used)))
            })
            .collect();
        Self {
            facts,
            free,
            agent: None,
        }
    }

    /// The same offer, made by the agent `id`, so a task that excludes that
    /// agent is not met.
    #[must_use]
    pub fn with_agent(mut self, id: impl Into<String>) -> Self {
        self.agent = Some(id.into());
        self
    }

    /// The capacity still free, per resource the host or agent declares.
    pub fn free(&self) -> &BTreeMap<String, Quantity> {
        &self.free
    }

    /// The offered facts as `<kind>.<name>`, such as `hardware.gpu`.
    pub fn facts(&self) -> BTreeMap<String, String> {
        self.facts
            .iter()
            .map(|(key, value)| (format!("{}.{}", key.kind.as_str(), key.name), value.clone()))
            .collect()
    }
}

/// What a runner host reports about itself.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HostFacts {
    /// Facts about the machine.
    pub hardware: BTreeMap<String, String>,
    /// Quantities its agents share.
    pub capacity: BTreeMap<String, String>,
    /// Installed versions.
    pub software: BTreeMap<String, String>,
}

/// The task tag whose value is an agent that may not take the task, such as
/// the author of the change a review is about.
pub const EXCLUDES_AGENT_TAG: &str = "io.magentos.task.excludes.agent";

/// Returns whether `offer` meets every requirement in `task_tags`.
///
/// A task tag that is a requirement (`io.magentos.task.requires.<kind>.<name>`,
/// or the older `requires.<name>`) needs the capability its constraint names:
/// a capacity needs that much free, anything else an offered value the
/// constraint accepts. A requirement whose value is no constraint is never
/// met. A task tag `io.magentos.task.excludes.agent` is not met by the agent
/// it names. Every other task tag is ignored. Tags are `(key, value)` pairs, the
/// value empty for a bare tag.
pub fn requirements_met(task_tags: &[(&str, &str)], offer: &Offer) -> bool {
    task_tags.iter().all(|(key, value)| {
        if *key == EXCLUDES_AGENT_TAG {
            return offer.agent.as_deref() != Some(*value);
        }
        let Some(capability) = CapabilityKey::required_by(key) else {
            return true;
        };
        let Ok(constraint) = Constraint::parse(capability.kind, value) else {
            return false;
        };
        match constraint {
            Constraint::Reserve(needed) => offer
                .free
                .get(&capability.name)
                .is_some_and(|free| *free >= needed),
            constraint => constraint.met_by(offer.facts.get(&capability).map(String::as_str)),
        }
    })
}

/// The capacity a task with tags `task_tags` holds on its host while it runs.
pub fn reservation(task_tags: &[(&str, &str)]) -> BTreeMap<String, Quantity> {
    let mut reserved: BTreeMap<String, Quantity> = BTreeMap::new();
    for (key, value) in task_tags {
        let Some(capability) = CapabilityKey::required_by(key) else {
            continue;
        };
        if let Ok(Constraint::Reserve(quantity)) = Constraint::parse(capability.kind, value) {
            let total = reserved.entry(capability.name).or_default();
            *total = total.saturating_add(quantity);
        }
    }
    reserved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(agent_tags: &[(&str, &str)]) -> Offer {
        Offer::new(agent_tags, &HostFacts::default(), &BTreeMap::new())
    }

    fn host() -> HostFacts {
        HostFacts {
            hardware: BTreeMap::from([("gpu".to_owned(), "nvidia-l4".to_owned())]),
            capacity: BTreeMap::from([("memory".to_owned(), "8gib".to_owned())]),
            software: BTreeMap::from([("rust".to_owned(), "1.90".to_owned())]),
        }
    }

    #[test]
    fn a_task_without_requirements_suits_every_agent() {
        assert!(requirements_met(&[], &offer(&[])));
        assert!(requirements_met(&[("team", "core")], &offer(&[])));
    }

    #[test]
    fn a_legacy_requirement_is_a_label_met_by_the_same_tag() {
        let task = [("requires.lang", "rust")];
        assert!(requirements_met(
            &task,
            &offer(&[("requires.lang", "rust")])
        ));
        assert!(requirements_met(
            &task,
            &offer(&[("io.magentos.agent.label.lang", "rust")])
        ));
        assert!(!requirements_met(&task, &offer(&[("requires.lang", "go")])));
        assert!(!requirements_met(
            &[("requires.gpu", "")],
            &offer(&[("gpu", "")])
        ));
    }

    #[test]
    fn host_facts_meet_requirements_and_agent_tags_override_them() {
        let empty = BTreeMap::new();
        let on_host = Offer::new(&[], &host(), &empty);
        for (key, value) in [
            ("io.magentos.task.requires.hardware.gpu", ""),
            (
                "io.magentos.task.requires.hardware.gpu",
                "in:nvidia-l4|nvidia-a100",
            ),
            ("io.magentos.task.requires.software.rust", ">=1.85"),
            ("io.magentos.task.requires.capacity.memory", "6gib"),
        ] {
            assert!(requirements_met(&[(key, value)], &on_host), "{key}={value}");
        }
        assert!(!requirements_met(
            &[("io.magentos.task.requires.software.rust", ">=1.91")],
            &on_host
        ));
        let pinned = Offer::new(
            &[("io.magentos.agent.software.rust", "1.80")],
            &host(),
            &empty,
        );
        assert!(!requirements_met(
            &[("io.magentos.task.requires.software.rust", ">=1.85")],
            &pinned
        ));
    }

    #[test]
    fn capacity_in_use_on_the_host_is_not_offered_again() {
        let task = [("io.magentos.task.requires.capacity.memory", "6gib")];
        let running = reservation(&task);
        assert!(requirements_met(
            &task,
            &Offer::new(&[], &host(), &BTreeMap::new())
        ));
        assert!(
            !requirements_met(&task, &Offer::new(&[], &host(), &running)),
            "two 6gib tasks never share an 8gib host"
        );
        let big = [("io.magentos.task.requires.capacity.memory", "9gib")];
        assert!(!requirements_met(
            &big,
            &Offer::new(&[], &host(), &BTreeMap::new())
        ));
    }

    #[test]
    fn every_requirement_must_be_met_and_a_malformed_one_never_is() {
        let task = [
            ("io.magentos.task.requires.hardware.gpu", ""),
            ("io.magentos.task.requires.label.team", "core"),
        ];
        let agent = offer(&[
            ("io.magentos.agent.hardware.gpu", "l4"),
            ("io.magentos.agent.label.team", "core"),
        ]);
        assert!(requirements_met(&task, &agent));
        assert!(!requirements_met(&task[..1], &offer(&[])));
        assert!(!requirements_met(
            &[("io.magentos.task.requires.capacity.memory", "lots")],
            &agent
        ));
    }

    #[test]
    fn a_task_excludes_the_agent_it_names() {
        let task = [(EXCLUDES_AGENT_TAG, "agent-1")];
        let host = host();
        let empty = BTreeMap::new();
        assert!(!requirements_met(
            &task,
            &Offer::new(&[], &host, &empty).with_agent("agent-1")
        ));
        assert!(requirements_met(
            &task,
            &Offer::new(&[], &host, &empty).with_agent("agent-2")
        ));
        assert!(requirements_met(&task, &Offer::new(&[], &host, &empty)));
    }

    #[test]
    fn a_role_is_met_only_by_an_agent_that_opted_in() {
        let task = [("io.magentos.task.requires.label.role.review", "")];
        assert!(!requirements_met(&task, &offer(&[])));
        assert!(requirements_met(
            &task,
            &offer(&[("io.magentos.agent.label.role.review", "")])
        ));
        assert!(!requirements_met(
            &task,
            &offer(&[("io.magentos.agent.label.role.test", "")])
        ));
    }

    #[test]
    fn a_reservation_sums_the_capacity_requirements() {
        let reserved = reservation(&[
            ("io.magentos.task.requires.capacity.memory", "2gib"),
            ("io.magentos.task.requires.capacity.cpu", "2"),
            ("io.magentos.task.requires.hardware.gpu", ""),
            ("team", "core"),
        ]);
        assert_eq!(reserved.len(), 2);
        assert_eq!(reserved["cpu"], Quantity::parse("2").unwrap());
    }
}
