//! Limits: the caps on splitting a task, the thresholds that tell a runner a
//! task is too big, and how much an agent may decide on its own, as a
//! versioned document (kind `limits`).
//!
//! A deployment starts with the built-in limits. The deployment's document
//! replaces them, and each scope below can only **tighten**: lower a cap, move
//! the subtask mode toward `off`, move a decision class toward asking a
//! person. [`Limits::effective`] folds the approved documents.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::versioning::{Layer, Rules};

/// Whether agents may split tasks, and how.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtaskMode {
    /// No agent splits; the runner's detection only logs a signal.
    #[default]
    Off,
    /// An agent proposes a split and a person accepts it.
    Propose,
    /// An agent with the capability creates the subtasks itself.
    Direct,
}

/// How a decision is taken, from the most autonomous to the least.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Autonomy {
    /// The agent decides, records why, and the decision is listed at review.
    Autonomous,
    /// The agent decides the recommended option and a person confirms at the
    /// review gate.
    RecommendProceed,
    /// A person answers first; nothing proceeds on this decision before.
    Ask,
    /// A person answers first, even when the review gate is off.
    AskAlways,
}

/// The kinds of decision an agent meets, each with its own level.
pub const DECISION_CLASSES: [&str; 10] = [
    "naming_and_layout",
    "equivalent_choice",
    "dependency",
    "data_model",
    "public_contract",
    "security_and_access",
    "scope_growth",
    "cross_repository",
    "irreversible",
    "size_over_caps",
];

/// What a split may do.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SubtaskLimits {
    /// Whether agents may split.
    #[serde(default)]
    pub mode: SubtaskMode,
    /// Levels of subtasks below a task.
    #[serde(default = "d_depth")]
    pub max_depth: u32,
    /// Subtasks one task has.
    #[serde(default = "d_children")]
    pub max_children: u32,
    /// Open tasks in one tree.
    #[serde(default = "d_tree")]
    pub max_tree: u32,
    /// Splits one task gets.
    #[serde(default = "d_splits")]
    pub max_splits_per_task: u32,
    /// Splits one agent makes in an hour.
    #[serde(default = "d_agent_hour")]
    pub max_splits_per_agent_hour: u32,
}

fn d_depth() -> u32 {
    magentos_contracts::MAX_SUBTASK_DEPTH
}
fn d_children() -> u32 {
    8
}
fn d_tree() -> u32 {
    25
}
fn d_splits() -> u32 {
    1
}
fn d_agent_hour() -> u32 {
    6
}

impl Default for SubtaskLimits {
    fn default() -> Self {
        Self {
            mode: SubtaskMode::Off,
            max_depth: d_depth(),
            max_children: d_children(),
            max_tree: d_tree(),
            max_splits_per_task: d_splits(),
            max_splits_per_agent_hour: d_agent_hour(),
        }
    }
}

/// When a runner decides a task is too big or has drifted.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Detection {
    /// Whether the runner looks at all.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Files a change touches.
    #[serde(default = "d_files")]
    pub max_files: u32,
    /// Lines a change adds and removes.
    #[serde(default = "d_lines")]
    pub max_lines: u32,
    /// Top-level directories a change spreads over.
    #[serde(default = "d_dirs")]
    pub max_top_level_dirs: u32,
}

fn yes() -> bool {
    true
}
fn d_files() -> u32 {
    40
}
fn d_lines() -> u32 {
    1500
}
fn d_dirs() -> u32 {
    4
}

impl Default for Detection {
    fn default() -> Self {
        Self {
            enabled: true,
            max_files: d_files(),
            max_lines: d_lines(),
            max_top_level_dirs: d_dirs(),
        }
    }
}

/// How much an agent decides on its own.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutonomyLimits {
    /// The level of each class of decision.
    #[serde(default = "default_classes")]
    pub classes: BTreeMap<String, Autonomy>,
    /// Below this declared confidence, ask.
    #[serde(default = "d_confidence")]
    pub min_confidence: f64,
    /// More viable options than this: ask.
    #[serde(default = "d_options")]
    pub max_options_before_asking: u32,
    /// Questions one feature may raise before the Architect must bundle.
    #[serde(default = "d_questions")]
    pub max_questions_per_feature: u32,
    /// Decisions an agent may take alone in one feature.
    #[serde(default = "d_autonomous")]
    pub max_autonomous_decisions_per_feature: u32,
    /// Hours a question waits; it stays held after, never auto-approved.
    #[serde(default = "d_timeout")]
    pub ask_timeout_hours: u32,
}

fn d_confidence() -> f64 {
    0.7
}
fn d_options() -> u32 {
    3
}
fn d_questions() -> u32 {
    5
}
fn d_autonomous() -> u32 {
    10
}
fn d_timeout() -> u32 {
    24
}

/// The levels a deployment starts with.
pub fn default_classes() -> BTreeMap<String, Autonomy> {
    use Autonomy::{Ask, AskAlways, Autonomous, RecommendProceed};
    [
        ("naming_and_layout", Autonomous),
        ("equivalent_choice", RecommendProceed),
        ("dependency", Ask),
        ("data_model", Ask),
        ("public_contract", Ask),
        ("security_and_access", AskAlways),
        ("scope_growth", Ask),
        ("cross_repository", Ask),
        ("irreversible", AskAlways),
        ("size_over_caps", Ask),
    ]
    .into_iter()
    .map(|(class, level)| (class.to_owned(), level))
    .collect()
}

impl Default for AutonomyLimits {
    fn default() -> Self {
        Self {
            classes: default_classes(),
            min_confidence: d_confidence(),
            max_options_before_asking: d_options(),
            max_questions_per_feature: d_questions(),
            max_autonomous_decisions_per_feature: d_autonomous(),
            ask_timeout_hours: d_timeout(),
        }
    }
}

/// Assisted feature creation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Assist {
    /// Whether a feature may be shaped by agents. Off until enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Whether a person reviews a brief before it becomes tasks.
    #[serde(default = "yes")]
    pub require_review: bool,
}

impl Default for Assist {
    fn default() -> Self {
        Self {
            enabled: false,
            require_review: true,
        }
    }
}

/// The limits document.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// Splitting.
    #[serde(default)]
    pub subtasks: SubtaskLimits,
    /// Too big, or off scope.
    #[serde(default)]
    pub detection: Detection,
    /// What agents decide alone.
    #[serde(default)]
    pub autonomy: AutonomyLimits,
    /// Assisted creation.
    #[serde(default)]
    pub assist: Assist,
}

impl Limits {
    /// Reads a stored document, or `None` when it does not hold.
    pub fn from_document(document: &Value) -> Option<Self> {
        serde_json::from_value(document.clone()).ok()
    }

    /// The limits as a document.
    pub fn to_document(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The level of a decision class; unknown classes ask, so a class nobody
    /// listed is never taken alone.
    pub fn level(&self, class: &str) -> Autonomy {
        self.autonomy
            .classes
            .get(class)
            .copied()
            .unwrap_or(Autonomy::Ask)
    }

    /// Folds the approved layers, widest first: the deployment's replaces the
    /// built-in limits, each below tightens.
    pub fn effective(layers: &[Layer]) -> Self {
        let mut result = Self::default();
        for layer in layers {
            let Some(limits) = Self::from_document(&layer.document) else {
                continue;
            };
            result = if layer.scope == magentos_contracts::Scope::Tenant {
                limits
            } else {
                // What a scope's document does not mention it inherits, so a
                // document that sets only the subtask caps does not switch
                // anything else off.
                let inherited = overlay(&result.to_document(), &layer.document);
                match Self::from_document(&inherited) {
                    Some(inner) => result.tightened_by(&inner),
                    None => continue,
                }
            };
        }
        result
    }

    /// `self` with `inner` applied, never looser than `self`.
    pub fn tightened_by(&self, inner: &Self) -> Self {
        let a = &self.subtasks;
        let b = &inner.subtasks;
        let mut classes = self.autonomy.classes.clone();
        for (class, level) in &inner.autonomy.classes {
            let current = classes.get(class).copied().unwrap_or(Autonomy::Ask);
            classes.insert(class.clone(), current.max(*level));
        }
        Self {
            subtasks: SubtaskLimits {
                mode: a.mode.min(b.mode),
                max_depth: a.max_depth.min(b.max_depth),
                max_children: a.max_children.min(b.max_children),
                max_tree: a.max_tree.min(b.max_tree),
                max_splits_per_task: a.max_splits_per_task.min(b.max_splits_per_task),
                max_splits_per_agent_hour: a
                    .max_splits_per_agent_hour
                    .min(b.max_splits_per_agent_hour),
            },
            detection: Detection {
                enabled: self.detection.enabled && inner.detection.enabled,
                max_files: self.detection.max_files.min(inner.detection.max_files),
                max_lines: self.detection.max_lines.min(inner.detection.max_lines),
                max_top_level_dirs: self
                    .detection
                    .max_top_level_dirs
                    .min(inner.detection.max_top_level_dirs),
            },
            autonomy: AutonomyLimits {
                classes,
                min_confidence: self
                    .autonomy
                    .min_confidence
                    .max(inner.autonomy.min_confidence),
                max_options_before_asking: self
                    .autonomy
                    .max_options_before_asking
                    .min(inner.autonomy.max_options_before_asking),
                max_questions_per_feature: self
                    .autonomy
                    .max_questions_per_feature
                    .min(inner.autonomy.max_questions_per_feature),
                max_autonomous_decisions_per_feature: self
                    .autonomy
                    .max_autonomous_decisions_per_feature
                    .min(inner.autonomy.max_autonomous_decisions_per_feature),
                ask_timeout_hours: self
                    .autonomy
                    .ask_timeout_hours
                    .max(inner.autonomy.ask_timeout_hours),
            },
            assist: Assist {
                enabled: self.assist.enabled && inner.assist.enabled,
                require_review: self.assist.require_review || inner.assist.require_review,
            },
        }
    }
}

/// `base` with every value `over` sets, objects merged key by key.
fn overlay(base: &Value, over: &Value) -> Value {
    match (base, over) {
        (Value::Object(base), Value::Object(over)) => {
            let mut merged = base.clone();
            for (key, value) in over {
                let next = merged
                    .get(key)
                    .map_or_else(|| value.clone(), |current| overlay(current, value));
                merged.insert(key.clone(), next);
            }
            Value::Object(merged)
        }
        (_, over) => over.clone(),
    }
}

/// The rules of a limits document.
pub struct LimitsRules;

impl Rules for LimitsRules {
    fn validate(&self, document: &Value) -> Result<(), String> {
        let limits: Limits =
            serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
        let s = &limits.subtasks;
        if s.max_depth > magentos_contracts::MAX_SUBTASK_DEPTH {
            return Err(format!(
                "max_depth is at most {} (the deployment's ceiling)",
                magentos_contracts::MAX_SUBTASK_DEPTH
            ));
        }
        for (name, value, ceiling) in [
            ("max_children", s.max_children, 100),
            ("max_tree", s.max_tree, 500),
            ("max_splits_per_task", s.max_splits_per_task, 10),
            (
                "max_splits_per_agent_hour",
                s.max_splits_per_agent_hour,
                1000,
            ),
        ] {
            if value == 0 || value > ceiling {
                return Err(format!("{name} is between 1 and {ceiling}"));
            }
        }
        let d = &limits.detection;
        for (name, value) in [
            ("max_files", d.max_files),
            ("max_lines", d.max_lines),
            ("max_top_level_dirs", d.max_top_level_dirs),
        ] {
            if value == 0 {
                return Err(format!("{name} is at least 1"));
            }
        }
        let a = &limits.autonomy;
        if !(0.0..=1.0).contains(&a.min_confidence) {
            return Err("min_confidence is between 0 and 1".to_owned());
        }
        if a.max_options_before_asking == 0
            || a.max_questions_per_feature == 0
            || a.ask_timeout_hours == 0
        {
            return Err("the question limits and the timeout are at least 1".to_owned());
        }
        for class in a.classes.keys() {
            if !DECISION_CLASSES.contains(&class.as_str()) {
                return Err(format!("`{class}` is not a class of decision"));
            }
        }
        // The hard floor: what touches security, access, or cannot be undone
        // is never decided alone.
        for class in ["security_and_access", "irreversible"] {
            if a.classes
                .get(class)
                .is_some_and(|level| *level != Autonomy::AskAlways)
            {
                return Err(format!("`{class}` always asks a person"));
            }
        }
        Ok(())
    }

    fn narrows(&self, outer: &Value, inner: &Value) -> Result<(), String> {
        let (Some(outer_limits), Some(inner)) = (
            Limits::from_document(outer),
            Limits::from_document(&overlay(outer, inner)),
        ) else {
            return Err("the limits do not hold".to_owned());
        };
        let outer = outer_limits;
        if outer.tightened_by(&inner) == inner {
            return Ok(());
        }
        // Say which values are looser.
        let outer_tight = outer.tightened_by(&inner);
        let mut loose = Vec::new();
        if inner.subtasks.mode > outer_tight.subtasks.mode {
            loose.push("subtasks.mode");
        }
        if inner.subtasks.max_depth > outer_tight.subtasks.max_depth {
            loose.push("subtasks.max_depth");
        }
        if inner.subtasks.max_children > outer_tight.subtasks.max_children {
            loose.push("subtasks.max_children");
        }
        if inner.subtasks.max_tree > outer_tight.subtasks.max_tree {
            loose.push("subtasks.max_tree");
        }
        if inner.subtasks.max_splits_per_task > outer_tight.subtasks.max_splits_per_task {
            loose.push("subtasks.max_splits_per_task");
        }
        if inner.subtasks.max_splits_per_agent_hour > outer_tight.subtasks.max_splits_per_agent_hour
        {
            loose.push("subtasks.max_splits_per_agent_hour");
        }
        if inner.autonomy.classes != outer_tight.autonomy.classes {
            loose.push("autonomy.classes");
        }
        if loose.is_empty() {
            loose.push("a value");
        }
        Err(format!(
            "{} is looser than the scopes above allow",
            loose.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn layer(scope: &str, document: Value) -> Layer {
        Layer {
            scope: magentos_contracts::Scope::parse(scope).unwrap(),
            document,
            enforced: false,
        }
    }

    #[test]
    fn the_defaults_validate_and_keep_splitting_off() {
        let limits = Limits::default();
        assert!(LimitsRules.validate(&limits.to_document()).is_ok());
        assert_eq!(limits.subtasks.mode, SubtaskMode::Off);
        assert!(!limits.assist.enabled);
        assert_eq!(limits.level("security_and_access"), Autonomy::AskAlways);
        assert_eq!(limits.level("no-such-class"), Autonomy::Ask);
    }

    #[test]
    fn security_and_irreversible_always_ask() {
        let doc = json!({"autonomy": {"classes": {"security_and_access": "autonomous"}}});
        assert!(LimitsRules.validate(&doc).is_err());
        let doc = json!({"autonomy": {"classes": {"irreversible": "ask"}}});
        assert!(LimitsRules.validate(&doc).is_err());
    }

    #[test]
    fn caps_stay_within_the_ceilings() {
        assert!(
            LimitsRules
                .validate(&json!({"subtasks": {"max_depth": 3}}))
                .is_err()
        );
        assert!(
            LimitsRules
                .validate(&json!({"subtasks": {"max_children": 0}}))
                .is_err()
        );
        assert!(
            LimitsRules
                .validate(&json!({"subtasks": {"max_children": 12}}))
                .is_ok()
        );
    }

    #[test]
    fn inner_scopes_only_tighten() {
        let org = json!({"subtasks": {"mode": "propose", "max_children": 6}});
        let project = json!({"subtasks": {"mode": "direct", "max_children": 4}});
        let layers = [
            layer("organization", org.clone()),
            layer("project", project.clone()),
        ];
        let limits = Limits::effective(&layers);
        assert_eq!(
            limits.subtasks.mode,
            SubtaskMode::Off,
            "defaults start off; org below deployment tightens to off"
        );
        assert_eq!(limits.subtasks.max_children, 4);
        assert!(LimitsRules.narrows(&org, &project).is_err());
        let tighter = json!({"subtasks": {"mode": "propose", "max_children": 3}});
        assert!(LimitsRules.narrows(&org, &tighter).is_ok());
    }

    #[test]
    fn the_deployment_may_turn_splitting_on() {
        let dep = json!({"subtasks": {"mode": "direct"}, "assist": {"enabled": true}});
        let org = json!({"subtasks": {"mode": "propose"}});
        let limits = Limits::effective(&[layer("deployment", dep), layer("organization", org)]);
        assert_eq!(limits.subtasks.mode, SubtaskMode::Propose);
        assert!(limits.assist.enabled);
    }

    #[test]
    fn a_class_can_only_move_toward_asking() {
        let outer = Limits::default();
        let mut inner = Limits::default();
        inner
            .autonomy
            .classes
            .insert("naming_and_layout".into(), Autonomy::Ask);
        let merged = outer.tightened_by(&inner);
        assert_eq!(merged.level("naming_and_layout"), Autonomy::Ask);
        let mut looser = Limits::default();
        looser
            .autonomy
            .classes
            .insert("dependency".into(), Autonomy::Autonomous);
        assert_eq!(
            outer.tightened_by(&looser).level("dependency"),
            Autonomy::Ask
        );
    }
}
