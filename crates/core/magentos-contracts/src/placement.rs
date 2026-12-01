//! Placement: how a project wants its ready tasks matched to runner slots,
//! and what each runner host accepts.
//!
//! A project's [`PlacementPolicy`] weighs what a placement costs: how long the
//! task waits to start, a cold start, the chance it fails, the host's load,
//! and its price, all in minutes. Its rules require, prefer, or avoid slots
//! for some tasks. A host's [`RunnerOffer`] is a hard limit the policy cannot
//! override. The planner (`magentos-worker`) reserves tasks for slots by
//! least total cost; agents still pull them.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{ProjectId, RepositoryId, UserId, ValidationError};

/// A preset of weights, and how the planner breaks ties.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum PlacementStrategy {
    /// Start each task as soon as possible, wherever.
    FastestStart,
    /// Keep a repository's tasks on hosts that have it warm.
    Affinity,
    /// Fill busy hosts first, so idle ones can be stopped.
    Pack,
    /// Spread tasks over hosts, so each has room.
    Spread,
    /// A bit of each.
    #[default]
    Balanced,
}

/// How much each term of a placement's cost counts. Every term is in
/// minutes: the wait to start, a cold start's setup, the expected minutes a
/// failure wastes, the host's load (a full host is 10), and the price (a
/// dollar is 10).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PlacementWeights {
    /// The wait before the task can start.
    pub start_delay: f64,
    /// Preparing a repository the host has no copy of.
    pub cold_start: f64,
    /// The time a failure would waste.
    pub failure: f64,
    /// The host's load; negative to prefer loaded hosts.
    pub load: f64,
    /// The price of the attempt.
    pub cost: f64,
}

impl PlacementStrategy {
    /// The weights of the preset.
    pub fn weights(self) -> PlacementWeights {
        let weights = |start_delay, cold_start, failure, load, cost| PlacementWeights {
            start_delay,
            cold_start,
            failure,
            load,
            cost,
        };
        match self {
            Self::FastestStart => weights(1.0, 1.0, 0.2, 0.0, 0.0),
            Self::Affinity => weights(0.3, 3.0, 0.5, 0.0, 0.0),
            Self::Pack => weights(0.5, 0.5, 0.5, -1.0, 0.2),
            Self::Spread => weights(0.5, 0.5, 0.5, 2.0, 0.0),
            Self::Balanced => weights(1.0, 1.0, 1.0, 0.5, 0.5),
        }
    }
}

/// Raises a waiting task's effective priority, so no tier starves: one step
/// per `minutes` waited, up to `max_boost`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Aging {
    /// Minutes of waiting worth one step of priority.
    pub minutes: u32,
    /// The most a task's priority rises.
    pub max_boost: i32,
}

/// What a rule does to the slots it matches, for the tasks it applies to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum RuleEffect {
    /// Only matching slots may take the task.
    Require,
    /// Matching slots cost `weight` × 10 minutes less.
    Prefer,
    /// Matching slots cost `weight` × 10 minutes more.
    Avoid,
}

/// Which tasks a rule applies to; every field set must hold.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskMatch {
    /// Effective priority at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_priority: Option<i32>,
    /// Effective priority at most this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_priority: Option<i32>,
    /// Tags the task carries; an empty value matches any.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
}

/// Which slots a rule acts on; every field set must hold.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SlotMatch {
    /// Free now, or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<bool>,
    /// The host has the task's repository, or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm: Option<bool>,
    /// The agent's harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// The agent's model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The host's facts, as `hardware.gpu` or `software.rust`; an empty
    /// value matches any.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: BTreeMap<String, String>,
}

/// `when` a task matches, `effect` the slots that match `slot`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PlacementRule {
    /// The tasks it applies to; all when empty.
    #[serde(default)]
    pub when: TaskMatch,
    /// What it does.
    pub effect: RuleEffect,
    /// The slots it acts on.
    #[serde(default)]
    pub slot: SlotMatch,
    /// How strongly a preference or an avoidance counts; 1 by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

/// How a project's ready tasks are matched to runner slots.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PlacementPolicy {
    /// The preset.
    #[serde(default)]
    pub strategy: PlacementStrategy,
    /// Replaces the preset's weights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<PlacementWeights>,
    /// How far ahead a task may be reserved for a slot that frees later.
    #[serde(default = "default_reservation_window")]
    pub reservation_window_seconds: u32,
    /// How much cheaper, as a share, a new placement must be to replace a
    /// task's reservation: it keeps reservations from flapping.
    #[serde(default = "default_switch_margin")]
    pub switch_margin: f64,
    /// Raises waiting tasks' priority; none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aging: Option<Aging>,
    /// The share of placements drawn by sampling from the estimates rather
    /// than by their expected values, so every slot keeps producing samples.
    #[serde(default = "default_exploration")]
    pub exploration: f64,
    /// Requirements, preferences, and avoidances, in order.
    #[serde(default)]
    pub rules: Vec<PlacementRule>,
}

fn default_reservation_window() -> u32 {
    300
}

fn default_switch_margin() -> f64 {
    0.1
}

fn default_exploration() -> f64 {
    0.05
}

impl Default for PlacementPolicy {
    fn default() -> Self {
        Self {
            strategy: PlacementStrategy::default(),
            weights: None,
            reservation_window_seconds: default_reservation_window(),
            switch_margin: default_switch_margin(),
            aging: None,
            exploration: default_exploration(),
            rules: Vec::new(),
        }
    }
}

impl PlacementPolicy {
    /// The weights that apply: the policy's, or its preset's.
    pub fn effective_weights(&self) -> PlacementWeights {
        self.weights.unwrap_or_else(|| self.strategy.weights())
    }
}

/// Most rules in a policy.
pub const MAX_PLACEMENT_RULES: usize = 32;
/// Longest reservation window: an hour.
pub const MAX_RESERVATION_WINDOW_SECONDS: u32 = 3600;

/// Checks a policy: finite weights within ±100, a window of at most an hour,
/// a switch margin and an exploration share between 0 and 0.5, aging of a
/// positive step and boost, and at most 32 rules, each with a positive
/// weight.
pub fn validate_placement_policy(policy: &PlacementPolicy) -> Result<(), ValidationError> {
    let invalid = |message| Err(ValidationError::InvalidPlacementPolicy(message));
    if let Some(weights) = policy.weights {
        let all = [
            weights.start_delay,
            weights.cold_start,
            weights.failure,
            weights.load,
            weights.cost,
        ];
        if all
            .iter()
            .any(|weight| !weight.is_finite() || weight.abs() > 100.0)
        {
            return invalid("each weight is a number between -100 and 100");
        }
    }
    if policy.reservation_window_seconds > MAX_RESERVATION_WINDOW_SECONDS {
        return invalid("reservation_window_seconds is at most 3600");
    }
    for share in [policy.switch_margin, policy.exploration] {
        if !(0.0..=0.5).contains(&share) {
            return invalid("switch_margin and exploration are between 0 and 0.5");
        }
    }
    if policy
        .aging
        .is_some_and(|aging| aging.minutes == 0 || aging.max_boost <= 0)
    {
        return invalid("aging needs minutes and max_boost above 0");
    }
    if policy.rules.len() > MAX_PLACEMENT_RULES {
        return invalid("a policy has at most 32 rules");
    }
    for rule in &policy.rules {
        if rule
            .weight
            .is_some_and(|weight| !weight.is_finite() || weight <= 0.0 || weight > 100.0)
        {
            return invalid("a rule's weight is above 0 and at most 100");
        }
        if rule.effect == RuleEffect::Require && rule.weight.is_some() {
            return invalid("a requirement has no weight");
        }
    }
    Ok(())
}

/// A project's placement policy as the API reports it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PlacementPolicyResponse {
    /// The project.
    pub project_id: ProjectId,
    /// The version, from 1; 0 for the defaults of a project that never set
    /// one.
    pub version: i32,
    /// The policy.
    pub policy: PlacementPolicy,
    /// Who defined it, when a user did.
    pub defined_by: Option<UserId>,
    /// When; absent for the defaults.
    pub defined_at: Option<DateTime<Utc>>,
}

/// What a runner host accepts. Hard limits: no policy overrides them.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RunnerOffer {
    /// Only these repositories' tasks; any when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<RepositoryId>,
    /// Only tasks of at least this effective priority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_priority: Option<i32>,
    /// Refuse tasks of repositories the host has no copy of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub warm_only: bool,
    /// Never reserve a task for this host if it would wait longer than this
    /// for a slot to free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wait_seconds: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_reads_from_toml_with_its_defaults() {
        let policy: PlacementPolicy = toml::from_str(
            r#"
            strategy = "pack"
            [aging]
            minutes = 30
            max_boost = 20
            [[rules]]
            effect = "prefer"
            weight = 2
            when = { min_priority = 50 }
            slot = { idle = true }
            [[rules]]
            effect = "require"
            when = { tags = { "io.magentos.task.requires.hardware.gpu" = "" } }
            slot = { facts = { "hardware.gpu" = "nvidia-l4" } }
            "#,
        )
        .unwrap();
        assert_eq!(policy.reservation_window_seconds, 300);
        assert_eq!(
            policy.effective_weights(),
            PlacementStrategy::Pack.weights()
        );
        assert_eq!(policy.rules[0].slot.idle, Some(true));
        assert_eq!(validate_placement_policy(&policy), Ok(()));
    }

    #[test]
    fn a_policy_out_of_bounds_is_refused() {
        let base = PlacementPolicy::default();
        assert_eq!(validate_placement_policy(&base), Ok(()));
        let prefer = |weight| PlacementRule {
            when: TaskMatch::default(),
            effect: RuleEffect::Prefer,
            slot: SlotMatch::default(),
            weight,
        };
        for invalid in [
            PlacementPolicy {
                exploration: 0.9,
                ..base.clone()
            },
            PlacementPolicy {
                reservation_window_seconds: 7200,
                ..base.clone()
            },
            PlacementPolicy {
                weights: Some(PlacementWeights {
                    load: f64::NAN,
                    ..PlacementStrategy::Balanced.weights()
                }),
                ..base.clone()
            },
            PlacementPolicy {
                aging: Some(Aging {
                    minutes: 0,
                    max_boost: 1,
                }),
                ..base.clone()
            },
            PlacementPolicy {
                rules: vec![prefer(Some(0.0))],
                ..base.clone()
            },
            PlacementPolicy {
                rules: vec![PlacementRule {
                    effect: RuleEffect::Require,
                    ..prefer(Some(1.0))
                }],
                ..base.clone()
            },
        ] {
            assert!(validate_placement_policy(&invalid).is_err(), "{invalid:?}");
        }
    }
}
