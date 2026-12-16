//! The planner's decision: which ready task each runner slot of a project
//! takes next.
//!
//! Pure. The caller gathers a [`Snapshot`] (the tasks, the slots with when
//! each frees, the hosts) and the estimates; [`plan`] checks requirements,
//! the reservation window, and each host's offer, weighs every remaining
//! placement with [`crate::placement::evaluate`], and matches them with
//! [`crate::matching::solve`]. A task keeps its current slot unless another
//! is cheaper by the policy's `switch_margin`, so reservations do not flap.

use std::collections::{BTreeMap, HashSet};

use magentos_contracts::{
    AgentId, PlacementCost, PlacementPolicy, Quantity, RepositoryId, RunnerHostId, RunnerOffer,
    TaskId,
};

use crate::{
    HostFacts, Offer,
    matching::{self, Host, Problem, Slot, Want},
    placement::{Estimates, SlotView, TaskView, effective_priority, evaluate},
    requirements_met, reservation,
};

/// A ready task.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadyTask {
    /// The task.
    pub id: TaskId,
    /// Its repository.
    pub repository: RepositoryId,
    /// Its priority.
    pub priority: i32,
    /// Minutes since it became ready.
    pub waiting_minutes: i64,
    /// Its tags, requirements included.
    pub tags: BTreeMap<String, String>,
    /// The agent it is reserved for now, if any.
    pub reserved_for: Option<AgentId>,
}

/// An agent's slot.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentSlot {
    /// The agent.
    pub agent: AgentId,
    /// Index of its host in [`Snapshot::hosts`].
    pub host: usize,
    /// Its harness.
    pub harness: Option<String>,
    /// Its model.
    pub model: Option<String>,
    /// Its tags, its own capabilities included.
    pub tags: BTreeMap<String, String>,
    /// Minutes until it frees: 0 when idle.
    pub free_in_minutes: f64,
}

/// A runner host, or an agent's own machine when it registered none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostState {
    /// The host, when registered.
    pub id: Option<RunnerHostId>,
    /// Its facts.
    pub facts: HostFacts,
    /// What it accepts.
    pub offer: RunnerOffer,
    /// The capacity its running tasks hold, all projects together.
    pub in_use: BTreeMap<String, Quantity>,
    /// The repositories it has a copy of.
    pub warm: HashSet<RepositoryId>,
    /// Its slots' busy share, 0 to 1.
    pub load: f64,
}

/// What the planner sees of a project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// The ready tasks.
    pub tasks: Vec<ReadyTask>,
    /// The enabled agents' slots.
    pub slots: Vec<AgentSlot>,
    /// Their hosts.
    pub hosts: Vec<HostState>,
}

/// One placement the planner chose.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// Index in [`Snapshot::tasks`].
    pub task: usize,
    /// Index in [`Snapshot::slots`].
    pub slot: usize,
    /// The task's priority once aged.
    pub effective_priority: i32,
    /// What it costs.
    pub cost: PlacementCost,
}

/// Matches `snapshot`'s ready tasks to its slots under `policy`, with
/// `estimates` for each task on each slot. Placements come highest effective
/// priority first; tasks left out wait.
pub fn plan(
    policy: &PlacementPolicy,
    snapshot: &Snapshot,
    mut estimates: impl FnMut(&ReadyTask, &AgentSlot) -> Estimates,
) -> Vec<Placement> {
    let window_minutes = f64::from(policy.reservation_window_seconds) / 60.0;
    let offers: Vec<Offer> = snapshot
        .slots
        .iter()
        .map(|slot| {
            let host = &snapshot.hosts[slot.host];
            let tags: Vec<(&str, &str)> = slot
                .tags
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str()))
                .collect();
            Offer::new(&tags, &host.facts, &host.in_use).with_agent(slot.agent.0.to_string())
        })
        .collect();

    let mut costs = Vec::with_capacity(snapshot.tasks.len());
    let mut wants = Vec::with_capacity(snapshot.tasks.len());
    for task in &snapshot.tasks {
        let tags: Vec<(&str, &str)> = task
            .tags
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let view = TaskView {
            priority: task.priority,
            waiting_minutes: task.waiting_minutes,
            repository: Some(task.repository),
            tags: task.tags.clone(),
        };
        wants.push(Want {
            priority: effective_priority(policy, &view),
            demand: reservation(&tags),
        });
        let row: Vec<Option<PlacementCost>> = snapshot
            .slots
            .iter()
            .zip(&offers)
            .map(|(slot, offer)| {
                if slot.free_in_minutes > window_minutes || !requirements_met(&tags, offer) {
                    return None;
                }
                let host = &snapshot.hosts[slot.host];
                let slot_view = SlotView {
                    free_in_minutes: slot.free_in_minutes,
                    warm: host.warm.contains(&task.repository),
                    load: host.load,
                    harness: slot.harness.clone(),
                    model: slot.model.clone(),
                    facts: offer.facts(),
                    offer: host.offer.clone(),
                };
                evaluate(policy, &view, &slot_view, &estimates(task, slot)).ok()
            })
            .collect();
        costs.push(row);
    }

    // The current reservation's cell is cheaper by the switch margin, so
    // another slot wins only when it saves at least that much.
    let problem = Problem {
        costs: snapshot
            .tasks
            .iter()
            .zip(&costs)
            .map(|(task, row)| {
                row.iter()
                    .zip(&snapshot.slots)
                    .map(|(cost, slot)| {
                        cost.map(|cost| {
                            let total = cost.total();
                            if task.reserved_for == Some(slot.agent) {
                                total - policy.switch_margin * total.abs().max(1.0)
                            } else {
                                total
                            }
                        })
                    })
                    .collect()
            })
            .collect(),
        tasks: wants,
        slots: snapshot
            .slots
            .iter()
            .map(|slot| Slot { host: slot.host })
            .collect(),
        hosts: snapshot
            .hosts
            .iter()
            .map(|host| Host {
                free: Offer::new(&[], &host.facts, &host.in_use).free().clone(),
            })
            .collect(),
    };
    let mut placements: Vec<Placement> = matching::solve(&problem)
        .into_iter()
        .enumerate()
        .filter_map(|(task, slot)| {
            let slot = slot?;
            Some(Placement {
                task,
                slot,
                effective_priority: problem.tasks[task].priority,
                cost: costs[task][slot]?,
            })
        })
        .collect();
    placements.sort_by_key(|placement| {
        (
            std::cmp::Reverse(placement.effective_priority),
            placement.task,
        )
    });
    placements
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{PlacementRule, PlacementStrategy, RuleEffect, SlotMatch, TaskMatch};
    use uuid::Uuid;

    use super::*;

    fn task(priority: i32) -> ReadyTask {
        ReadyTask {
            id: TaskId(Uuid::new_v4()),
            repository: RepositoryId(Uuid::nil()),
            priority,
            waiting_minutes: 0,
            tags: BTreeMap::new(),
            reserved_for: None,
        }
    }

    fn slot(host: usize, free_in_minutes: f64) -> AgentSlot {
        AgentSlot {
            agent: AgentId(Uuid::new_v4()),
            host,
            harness: None,
            model: None,
            tags: BTreeMap::new(),
            free_in_minutes,
        }
    }

    fn host(memory: &str, load: f64) -> HostState {
        HostState {
            facts: HostFacts {
                capacity: BTreeMap::from([("memory".to_owned(), memory.to_owned())]),
                ..HostFacts::default()
            },
            load,
            ..HostState::default()
        }
    }

    fn neutral(_: &ReadyTask, _: &AgentSlot) -> Estimates {
        Estimates::default()
    }

    fn needs(memory: &str) -> BTreeMap<String, String> {
        BTreeMap::from([(
            "io.magentos.task.requires.capacity.memory".to_owned(),
            memory.to_owned(),
        )])
    }

    #[test]
    fn pack_and_spread_choose_different_hosts() {
        let snapshot = Snapshot {
            tasks: vec![task(0)],
            slots: vec![slot(0, 0.0), slot(1, 0.0)],
            hosts: vec![host("16gib", 0.75), host("16gib", 0.0)],
        };
        let chosen = |strategy| {
            let policy = PlacementPolicy {
                strategy,
                ..PlacementPolicy::default()
            };
            plan(&policy, &snapshot, neutral)[0].slot
        };
        assert_eq!(chosen(PlacementStrategy::Pack), 0, "the loaded host");
        assert_eq!(chosen(PlacementStrategy::Spread), 1, "the empty host");
    }

    #[test]
    fn capacity_and_requirements_hold_across_slots() {
        let mut eight = task(0);
        eight.tags = needs("8gib");
        let mut six = [task(0), task(0)];
        for task in &mut six {
            task.tags = needs("6gib");
        }
        let snapshot = Snapshot {
            tasks: vec![eight, six[0].clone(), six[1].clone()],
            slots: vec![slot(0, 0.0), slot(1, 0.0), slot(1, 0.0)],
            hosts: vec![host("4gib", 0.0), host("8gib", 0.0)],
        };
        let placements = plan(&PlacementPolicy::default(), &snapshot, neutral);
        // The 8 GiB task fits only host 1; then nothing else does.
        assert_eq!(placements.len(), 1, "{placements:?}");
        assert!(placements[0].slot >= 1);
        assert!(
            !placements.iter().any(|p| p.slot == 0),
            "the 4 GiB host takes none"
        );
    }

    #[test]
    fn a_slot_freeing_after_the_window_takes_nothing() {
        let snapshot = Snapshot {
            tasks: vec![task(0)],
            slots: vec![slot(0, 6.0)],
            hosts: vec![host("8gib", 1.0)],
        };
        assert!(plan(&PlacementPolicy::default(), &snapshot, neutral).is_empty());
        let wider = PlacementPolicy {
            reservation_window_seconds: 600,
            ..PlacementPolicy::default()
        };
        assert_eq!(plan(&wider, &snapshot, neutral).len(), 1);
    }

    #[test]
    fn urgent_work_preferring_idle_slots_never_waits_for_a_busy_one() {
        let urgent = task(80);
        let prefer_idle = PlacementPolicy {
            strategy: PlacementStrategy::Affinity,
            rules: vec![PlacementRule {
                when: TaskMatch {
                    min_priority: Some(50),
                    ..TaskMatch::default()
                },
                effect: RuleEffect::Prefer,
                slot: SlotMatch {
                    idle: Some(true),
                    ..SlotMatch::default()
                },
                weight: Some(5.0),
            }],
            ..PlacementPolicy::default()
        };
        // The busy host is warm, the idle one cold: affinity alone waits.
        let mut warm = host("8gib", 1.0);
        warm.warm.insert(urgent.repository);
        let snapshot = Snapshot {
            tasks: vec![urgent],
            slots: vec![slot(0, 2.0), slot(1, 0.0)],
            hosts: vec![warm, host("8gib", 0.0)],
        };
        let cold_start = |_: &ReadyTask, _: &AgentSlot| Estimates {
            cold_start_minutes: 5.0,
            ..Estimates::default()
        };
        let affinity_only = PlacementPolicy {
            rules: Vec::new(),
            ..prefer_idle.clone()
        };
        assert_eq!(plan(&affinity_only, &snapshot, cold_start)[0].slot, 0);
        assert_eq!(plan(&prefer_idle, &snapshot, cold_start)[0].slot, 1);
    }

    #[test]
    fn a_reservation_moves_only_for_a_saving_beyond_the_margin() {
        let mut reserved = task(0);
        let snapshot = |reserved: ReadyTask, other_free_in: f64| {
            let slots = vec![slot(0, 1.0), slot(1, other_free_in)];
            let mut reserved = reserved;
            reserved.reserved_for = Some(slots[0].agent);
            Snapshot {
                tasks: vec![reserved],
                slots,
                hosts: vec![host("8gib", 0.0), host("8gib", 0.0)],
            }
        };
        let policy = PlacementPolicy {
            switch_margin: 0.5,
            ..PlacementPolicy::default()
        };
        reserved.waiting_minutes = 0;
        // 1 minute against 0.8: not worth a move at a 50% margin.
        assert_eq!(
            plan(&policy, &snapshot(reserved.clone(), 0.8), neutral)[0].slot,
            0
        );
        // 1 minute against 0: worth it.
        assert_eq!(plan(&policy, &snapshot(reserved, 0.0), neutral)[0].slot, 1);
    }

    #[test]
    fn aging_lets_a_waiting_task_overtake_newer_urgent_work() {
        let policy = PlacementPolicy {
            aging: Some(magentos_contracts::Aging {
                minutes: 10,
                max_boost: 100,
            }),
            ..PlacementPolicy::default()
        };
        let mut old = task(1);
        old.waiting_minutes = 600;
        let snapshot = Snapshot {
            tasks: vec![task(50), old],
            slots: vec![slot(0, 0.0)],
            hosts: vec![host("8gib", 0.0)],
        };
        let placements = plan(&policy, &snapshot, neutral);
        assert_eq!(placements[0].task, 1, "1 + 60 beats 50");
        assert_eq!(placements[0].effective_priority, 61);
        let fifo = plan(&PlacementPolicy::default(), &snapshot, neutral);
        assert_eq!(fifo[0].task, 0, "without aging, priority wins");
    }
}
