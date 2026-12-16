//! What placing a task on a runner slot costs under a project's policy, or
//! why it may not go there.
//!
//! Pure: the planner gathers the task, the slot, and the estimates, and
//! [`evaluate`] weighs them. Every term is in minutes (see
//! [`PlacementWeights`]), so a breakdown reads as "this placement loses N
//! minutes". The planner then matches tasks to slots by least total cost.

use std::collections::BTreeMap;

use magentos_contracts::{
    PlacementCost, PlacementPolicy, PlacementWeights, RepositoryId, RuleEffect, RunnerOffer,
    SlotMatch, TaskMatch,
};

/// Start of a task tag that prefers a fact of the slot's host, such as
/// `io.magentos.task.prefers.software.docker`: a slot that has it costs
/// [`RULE_MINUTES`] less, and one without it is still allowed.
pub const PREFERS_PREFIX: &str = "io.magentos.task.prefers.";

/// A full host's load, in minutes.
pub const LOAD_MINUTES: f64 = 10.0;
/// A dollar, in minutes.
pub const DOLLAR_MINUTES: f64 = 10.0;
/// A preference or avoidance of weight 1, in minutes.
pub const RULE_MINUTES: f64 = 10.0;

/// The task to place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskView {
    /// Its priority, before aging.
    pub priority: i32,
    /// Minutes it has waited to be ready and unclaimed.
    pub waiting_minutes: i64,
    /// Its repository.
    pub repository: Option<RepositoryId>,
    /// Its tags.
    pub tags: BTreeMap<String, String>,
}

/// The slot it might go to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlotView {
    /// Minutes until it is free: 0 when idle.
    pub free_in_minutes: f64,
    /// Whether the host has the task's repository.
    pub warm: bool,
    /// The host's busy share, 0 to 1.
    pub load: f64,
    /// The agent's harness.
    pub harness: Option<String>,
    /// The agent's model.
    pub model: Option<String>,
    /// The host's facts, as `hardware.gpu` or `software.rust`.
    pub facts: BTreeMap<String, String>,
    /// What the host accepts.
    pub offer: RunnerOffer,
}

/// What the estimates say about this task on this slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Estimates {
    /// Minutes to prepare a repository the host has no copy of.
    pub cold_start_minutes: f64,
    /// Chance the attempt fails, 0 to 1.
    pub failure_probability: f64,
    /// Minutes the attempt takes.
    pub duration_minutes: f64,
    /// Its price in dollars.
    pub cost_usd: f64,
}

/// Why a task may not go to a slot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Forbidden {
    /// The host takes other repositories only.
    RepositoryNotOffered,
    /// The task's priority is below what the host accepts.
    BelowMinPriority,
    /// The host takes warm repositories only.
    Cold,
    /// The slot frees later than the host lets a task wait.
    WaitTooLong,
    /// Rule `index` requires another kind of slot.
    RuleRequires(usize),
}

/// The task's priority once aged: one step per `aging.minutes` waited, up to
/// `aging.max_boost`.
pub fn effective_priority(policy: &PlacementPolicy, task: &TaskView) -> i32 {
    let Some(aging) = policy.aging else {
        return task.priority;
    };
    let steps = task.waiting_minutes.max(0) / i64::from(aging.minutes.max(1));
    let boost = i32::try_from(steps)
        .unwrap_or(i32::MAX)
        .min(aging.max_boost);
    task.priority.saturating_add(boost)
}

/// What placing `task` on `slot` costs under `policy`, or why it may not.
pub fn evaluate(
    policy: &PlacementPolicy,
    task: &TaskView,
    slot: &SlotView,
    estimates: &Estimates,
) -> Result<PlacementCost, Forbidden> {
    let priority = effective_priority(policy, task);
    let offer = &slot.offer;
    if !offer.repositories.is_empty()
        && !task
            .repository
            .is_some_and(|repository| offer.repositories.contains(&repository))
    {
        return Err(Forbidden::RepositoryNotOffered);
    }
    if offer.min_priority.is_some_and(|min| priority < min) {
        return Err(Forbidden::BelowMinPriority);
    }
    if offer.warm_only && !slot.warm {
        return Err(Forbidden::Cold);
    }
    if offer
        .max_wait_seconds
        .is_some_and(|max| slot.free_in_minutes * 60.0 > f64::from(max))
    {
        return Err(Forbidden::WaitTooLong);
    }
    let mut rules = 0.0;
    for (index, rule) in policy.rules.iter().enumerate() {
        if !task_matches(&rule.when, priority, task) {
            continue;
        }
        let matched = slot_matches(&rule.slot, slot);
        let weight = rule.weight.unwrap_or(1.0) * RULE_MINUTES;
        match rule.effect {
            RuleEffect::Require if !matched => return Err(Forbidden::RuleRequires(index)),
            RuleEffect::Require => {}
            RuleEffect::Prefer if matched => rules -= weight,
            RuleEffect::Avoid if matched => rules += weight,
            RuleEffect::Prefer | RuleEffect::Avoid => {}
        }
    }
    for (key, value) in &task.tags {
        if let Some(fact) = key.strip_prefix(PREFERS_PREFIX)
            && slot
                .facts
                .get(fact)
                .is_some_and(|actual| value.is_empty() || actual == value)
        {
            rules -= RULE_MINUTES;
        }
    }
    let PlacementWeights {
        start_delay,
        cold_start,
        failure,
        load,
        cost,
    } = policy.effective_weights();
    Ok(PlacementCost {
        start_delay: start_delay * slot.free_in_minutes.max(0.0),
        cold_start: if slot.warm {
            0.0
        } else {
            cold_start * estimates.cold_start_minutes.max(0.0)
        },
        failure: failure
            * estimates.failure_probability.clamp(0.0, 1.0)
            * estimates.duration_minutes.max(0.0),
        load: load * slot.load.clamp(0.0, 1.0) * LOAD_MINUTES,
        cost: cost * estimates.cost_usd.max(0.0) * DOLLAR_MINUTES,
        rules,
    })
}

fn task_matches(when: &TaskMatch, priority: i32, task: &TaskView) -> bool {
    when.min_priority.is_none_or(|min| priority >= min)
        && when.max_priority.is_none_or(|max| priority <= max)
        && facts_match(&when.tags, &task.tags)
}

fn slot_matches(wanted: &SlotMatch, slot: &SlotView) -> bool {
    wanted
        .idle
        .is_none_or(|idle| idle == (slot.free_in_minutes <= 0.0))
        && wanted.warm.is_none_or(|warm| warm == slot.warm)
        && wanted
            .harness
            .as_ref()
            .is_none_or(|harness| slot.harness.as_ref() == Some(harness))
        && wanted
            .model
            .as_ref()
            .is_none_or(|model| slot.model.as_ref() == Some(model))
        && facts_match(&wanted.facts, &slot.facts)
}

/// Whether `have` holds every key of `want`, with its value unless empty.
fn facts_match(want: &BTreeMap<String, String>, have: &BTreeMap<String, String>) -> bool {
    want.iter().all(|(key, value)| {
        have.get(key)
            .is_some_and(|actual| value.is_empty() || actual == value)
    })
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{Aging, PlacementRule, PlacementStrategy};
    use uuid::Uuid;

    use super::*;

    fn policy(strategy: PlacementStrategy) -> PlacementPolicy {
        PlacementPolicy {
            strategy,
            ..PlacementPolicy::default()
        }
    }

    fn idle() -> SlotView {
        SlotView {
            warm: true,
            ..SlotView::default()
        }
    }

    fn busy(minutes: f64) -> SlotView {
        SlotView {
            free_in_minutes: minutes,
            load: 1.0,
            ..idle()
        }
    }

    fn estimates() -> Estimates {
        Estimates {
            cold_start_minutes: 4.0,
            failure_probability: 0.25,
            duration_minutes: 20.0,
            cost_usd: 0.5,
        }
    }

    fn total(policy: &PlacementPolicy, slot: &SlotView) -> f64 {
        evaluate(policy, &TaskView::default(), slot, &estimates())
            .unwrap()
            .total()
    }

    #[test]
    fn a_task_prefers_a_slot_whose_host_has_a_fact() {
        let task = TaskView {
            tags: BTreeMap::from([(
                "io.magentos.task.prefers.software.docker".to_owned(),
                String::new(),
            )]),
            ..TaskView::default()
        };
        let with = SlotView {
            facts: BTreeMap::from([("software.docker".to_owned(), "27".to_owned())]),
            ..idle()
        };
        let policy = policy(PlacementStrategy::Balanced);
        let cost = |slot: &SlotView| evaluate(&policy, &task, slot, &estimates()).unwrap();
        assert_eq!(cost(&with).rules, -RULE_MINUTES);
        assert_eq!(cost(&idle()).rules, 0.0);
    }

    #[test]
    fn each_term_is_weighted_minutes() {
        let breakdown = evaluate(
            &policy(PlacementStrategy::Balanced),
            &TaskView::default(),
            &SlotView {
                free_in_minutes: 3.0,
                warm: false,
                load: 0.5,
                ..SlotView::default()
            },
            &estimates(),
        )
        .unwrap();
        assert_eq!(
            breakdown,
            PlacementCost {
                start_delay: 3.0,
                cold_start: 4.0,
                failure: 5.0,
                load: 2.5,
                cost: 2.5,
                rules: 0.0,
            }
        );
        assert_eq!(breakdown.total(), 17.0);
    }

    #[test]
    fn strategies_order_slots_differently() {
        let (free, loaded) = (idle(), busy(2.0));
        let pack = policy(PlacementStrategy::Pack);
        assert!(
            total(&pack, &loaded) < total(&pack, &free),
            "pack fills busy hosts"
        );
        let spread = policy(PlacementStrategy::Spread);
        assert!(
            total(&spread, &free) < total(&spread, &loaded),
            "spread does not"
        );
        let cold = SlotView {
            warm: false,
            ..idle()
        };
        let affinity = policy(PlacementStrategy::Affinity);
        assert!(
            total(&affinity, &busy(5.0)) < total(&affinity, &cold),
            "affinity waits"
        );
        let fastest = policy(PlacementStrategy::FastestStart);
        assert!(
            total(&fastest, &cold) < total(&fastest, &busy(5.0)),
            "fastest does not"
        );
    }

    #[test]
    fn the_offer_is_a_hard_limit() {
        let any = policy(PlacementStrategy::Balanced);
        let task = TaskView {
            priority: 10,
            repository: Some(RepositoryId(Uuid::nil())),
            ..TaskView::default()
        };
        let with = |offer: RunnerOffer, slot: SlotView| SlotView { offer, ..slot };
        let cases = [
            (
                RunnerOffer {
                    repositories: vec![RepositoryId(Uuid::new_v4())],
                    ..RunnerOffer::default()
                },
                idle(),
                Forbidden::RepositoryNotOffered,
            ),
            (
                RunnerOffer {
                    min_priority: Some(11),
                    ..RunnerOffer::default()
                },
                idle(),
                Forbidden::BelowMinPriority,
            ),
            (
                RunnerOffer {
                    warm_only: true,
                    ..RunnerOffer::default()
                },
                SlotView {
                    warm: false,
                    ..idle()
                },
                Forbidden::Cold,
            ),
            (
                RunnerOffer {
                    max_wait_seconds: Some(60),
                    ..RunnerOffer::default()
                },
                busy(2.0),
                Forbidden::WaitTooLong,
            ),
        ];
        for (offer, slot, reason) in cases {
            assert_eq!(
                evaluate(&any, &task, &with(offer, slot), &estimates()),
                Err(reason)
            );
        }
        let offered = RunnerOffer {
            repositories: vec![RepositoryId(Uuid::nil())],
            min_priority: Some(10),
            max_wait_seconds: Some(120),
            warm_only: true,
        };
        assert!(evaluate(&any, &task, &with(offered, busy(2.0)), &estimates()).is_ok());
    }

    #[test]
    fn rules_require_prefer_and_avoid_for_the_tasks_they_match() {
        let urgent = TaskView {
            priority: 80,
            ..TaskView::default()
        };
        let routine = TaskView::default();
        let prefer_idle = PlacementPolicy {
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
                weight: Some(2.0),
            }],
            ..PlacementPolicy::default()
        };
        let cost = |task: &TaskView, slot: &SlotView| {
            evaluate(&prefer_idle, task, slot, &estimates()).unwrap()
        };
        assert_eq!(cost(&urgent, &idle()).rules, -20.0);
        assert_eq!(cost(&urgent, &busy(1.0)).rules, 0.0);
        assert_eq!(
            cost(&routine, &idle()).rules,
            0.0,
            "the rule is for urgent tasks"
        );

        let gpu_only = PlacementPolicy {
            rules: vec![PlacementRule {
                when: TaskMatch {
                    tags: BTreeMap::from([("kind".to_owned(), "ml".to_owned())]),
                    ..TaskMatch::default()
                },
                effect: RuleEffect::Require,
                slot: SlotMatch {
                    facts: BTreeMap::from([("hardware.gpu".to_owned(), String::new())]),
                    ..SlotMatch::default()
                },
                weight: None,
            }],
            ..PlacementPolicy::default()
        };
        let ml = TaskView {
            tags: BTreeMap::from([("kind".to_owned(), "ml".to_owned())]),
            ..TaskView::default()
        };
        let gpu = SlotView {
            facts: BTreeMap::from([("hardware.gpu".to_owned(), "l4".to_owned())]),
            ..idle()
        };
        assert_eq!(
            evaluate(&gpu_only, &ml, &idle(), &estimates()),
            Err(Forbidden::RuleRequires(0))
        );
        assert!(evaluate(&gpu_only, &ml, &gpu, &estimates()).is_ok());
        assert!(evaluate(&gpu_only, &routine, &idle(), &estimates()).is_ok());

        let avoid_codex = PlacementPolicy {
            rules: vec![PlacementRule {
                when: TaskMatch::default(),
                effect: RuleEffect::Avoid,
                slot: SlotMatch {
                    harness: Some("codex".to_owned()),
                    ..SlotMatch::default()
                },
                weight: None,
            }],
            ..PlacementPolicy::default()
        };
        let codex = SlotView {
            harness: Some("codex".to_owned()),
            ..idle()
        };
        assert_eq!(
            evaluate(&avoid_codex, &routine, &codex, &estimates())
                .unwrap()
                .rules,
            10.0
        );
    }

    #[test]
    fn aging_raises_priority_up_to_its_cap() {
        let aging = PlacementPolicy {
            aging: Some(Aging {
                minutes: 10,
                max_boost: 5,
            }),
            ..PlacementPolicy::default()
        };
        let waited = |minutes| TaskView {
            priority: 1,
            waiting_minutes: minutes,
            ..TaskView::default()
        };
        assert_eq!(effective_priority(&aging, &waited(0)), 1);
        assert_eq!(effective_priority(&aging, &waited(35)), 4);
        assert_eq!(effective_priority(&aging, &waited(10_000)), 6);
        assert_eq!(
            effective_priority(&PlacementPolicy::default(), &waited(10_000)),
            1
        );
    }
}
