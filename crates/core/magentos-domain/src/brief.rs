//! Feature briefs: a goal shaped by agents and people before it becomes tasks,
//! as a versioned document (kind `feature_brief`), and the rule that decides
//! which of its decisions an agent may take alone.
//!
//! A brief holds the goal, what is in and out of scope, the acceptance
//! criteria, the **decisions** the work needs (each with its options and its
//! class), and the **tasks** the plan came to. The author of a decision says
//! how sure it is, but the server also reads what the brief touches (paths of
//! migrations, contracts, manifests, access code) and the **stricter of the
//! two wins**: a decision declared `autonomous` that touches a contract still
//! asks. [`check_materializable`] lists what stands between a brief and its
//! tasks.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    limits::{Autonomy, Limits},
    versioning::Rules,
};

/// Most decisions in a brief.
pub const MAX_DECISIONS: usize = 50;
/// Most options in a decision.
pub const MAX_OPTIONS: usize = 10;
/// Most tasks in a brief.
pub const MAX_TASKS: usize = 100;

/// One way to decide.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionOption {
    /// A short name.
    pub label: String,
    /// What it is.
    #[serde(default)]
    pub summary: String,
    /// What it costs and what it risks.
    #[serde(default)]
    pub tradeoffs: String,
    /// Whether the author recommends it.
    #[serde(default)]
    pub recommended: bool,
}

/// Who took a decision.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decider {
    /// An agent, alone.
    Agent,
    /// A person.
    Person,
}

/// The answer to a decision.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The label of the option chosen.
    pub choice: String,
    /// Who chose.
    pub by: Decider,
    /// Why, in the decider's words.
    #[serde(default)]
    pub rationale: String,
}

/// A decision the work needs.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    /// Its id, unique in the brief.
    pub id: String,
    /// The class that sets its level, one of [`crate::limits::DECISION_CLASSES`].
    pub class: String,
    /// What is decided.
    pub question: String,
    /// The ways to decide it.
    #[serde(default)]
    pub options: Vec<DecisionOption>,
    /// How sure the author is, from 0 to 1.
    #[serde(default = "full_confidence")]
    pub confidence: f64,
    /// Paths the decision touches, which the server reads too.
    #[serde(default)]
    pub paths: Vec<String>,
    /// The answer, once there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

fn full_confidence() -> f64 {
    1.0
}

/// A task the plan came to.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BriefTask {
    /// Concise work description.
    pub title: String,
    /// What to do.
    #[serde(default)]
    pub description: String,
    /// Urgency, -100 to 100.
    #[serde(default)]
    pub priority: i32,
    /// Positions of the earlier tasks this one waits for.
    #[serde(default)]
    pub depends_on: Vec<u32>,
    /// Paths the task is expected to touch, which the server reads.
    #[serde(default)]
    pub paths: Vec<String>,
}

/// The brief document.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    /// The feature's title, which becomes the root task's.
    #[serde(default)]
    pub title: String,
    /// What and why.
    #[serde(default)]
    pub goal: String,
    /// What is in scope.
    #[serde(default)]
    pub scope: Vec<String>,
    /// What is out of scope.
    #[serde(default)]
    pub non_goals: Vec<String>,
    /// How a reviewer tells it is done.
    #[serde(default)]
    pub criteria: Vec<String>,
    /// The decisions the work needs.
    #[serde(default)]
    pub decisions: Vec<Decision>,
    /// The tasks the plan came to.
    #[serde(default)]
    pub tasks: Vec<BriefTask>,
}

impl Brief {
    /// Reads a stored document, or `None` when it does not hold.
    pub fn from_document(document: &Value) -> Option<Self> {
        serde_json::from_value(document.clone()).ok()
    }
}

/// Classes a path implies, whatever the author declared.
pub fn classes_of_path(path: &str) -> BTreeSet<&'static str> {
    let path = path.to_ascii_lowercase();
    let mut classes = BTreeSet::new();
    let has = |needles: &[&str]| needles.iter().any(|needle| path.contains(needle));
    if has(&["migrations/", ".sql", "schema."]) {
        classes.insert("data_model");
    }
    if has(&["contracts", "openapi", "/api/", "proto/", ".proto"]) {
        classes.insert("public_contract");
    }
    if has(&[
        "cargo.toml",
        "cargo.lock",
        "package.json",
        "package-lock.json",
        "pnpm-lock",
        "yarn.lock",
        "go.mod",
        "requirements",
        "pyproject",
    ]) {
        classes.insert("dependency");
    }
    if has(&[
        ".github/",
        ".magentos.toml",
        "auth",
        "secret",
        "access",
        "permission",
        "credential",
        "crypto",
    ]) {
        classes.insert("security_and_access");
    }
    classes
}

/// Why a decision asks, and at what level.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Evaluation {
    /// The level the decision is taken at.
    pub level: Autonomy,
    /// What raised it above `autonomous`, one reason each.
    pub reasons: Vec<String>,
}

/// The level of `decision` in `brief` under `limits`: the strictest of its
/// declared class, the classes its paths imply, its confidence, its number of
/// options, and the size of the plan.
pub fn evaluate(limits: &Limits, brief: &Brief, decision: &Decision) -> Evaluation {
    let mut level = limits.level(&decision.class);
    let mut reasons = Vec::new();
    if level > Autonomy::Autonomous {
        reasons.push(format!("its class `{}` is `{:?}`", decision.class, level));
    }
    let mut raise = |new: Autonomy, why: String, level: &mut Autonomy| {
        if new > Autonomy::Autonomous {
            reasons.push(why);
        }
        *level = (*level).max(new);
    };
    let mut implied = BTreeSet::new();
    for path in &decision.paths {
        implied.extend(classes_of_path(path));
    }
    for class in implied {
        raise(
            limits.level(class),
            format!("it touches `{class}` paths"),
            &mut level,
        );
    }
    if decision.confidence < limits.autonomy.min_confidence {
        raise(
            Autonomy::Ask,
            format!(
                "confidence {:.2} is below {:.2}",
                decision.confidence, limits.autonomy.min_confidence
            ),
            &mut level,
        );
    }
    if u32::try_from(decision.options.len()).unwrap_or(u32::MAX)
        > limits.autonomy.max_options_before_asking
    {
        raise(
            Autonomy::Ask,
            format!(
                "{} options are more than {}",
                decision.options.len(),
                limits.autonomy.max_options_before_asking
            ),
            &mut level,
        );
    } else if decision.options.len() > 1 {
        raise(
            Autonomy::RecommendProceed,
            "more than one option is viable".to_owned(),
            &mut level,
        );
    }
    if u32::try_from(brief.tasks.len()).unwrap_or(u32::MAX) > limits.subtasks.max_children {
        raise(
            limits.level("size_over_caps"),
            format!(
                "the plan has {} tasks, over the {} a task may have",
                brief.tasks.len(),
                limits.subtasks.max_children
            ),
            &mut level,
        );
    }
    Evaluation { level, reasons }
}

/// What stands between a brief and its tasks, one line each; empty when it
/// may be materialized.
pub fn check_materializable(limits: &Limits, brief: &Brief) -> Vec<String> {
    let mut problems = Vec::new();
    if brief.title.trim().is_empty() {
        problems.push("the brief has no title".to_owned());
    }
    if brief.tasks.is_empty() {
        problems.push("the brief has no tasks".to_owned());
    }
    let mut alone = 0u32;
    for decision in &brief.decisions {
        let evaluation = evaluate(limits, brief, decision);
        let answered_by = decision.answer.as_ref().map(|answer| answer.by);
        match (evaluation.level, answered_by) {
            (Autonomy::Ask | Autonomy::AskAlways, Some(Decider::Person)) => {}
            (Autonomy::Ask | Autonomy::AskAlways, _) => problems.push(format!(
                "decision `{}` needs a person to answer ({})",
                decision.id,
                evaluation.reasons.join("; ")
            )),
            (Autonomy::RecommendProceed | Autonomy::Autonomous, None) => {
                problems.push(format!("decision `{}` has no answer yet", decision.id))
            }
            (_, Some(Decider::Agent)) => alone += 1,
            (_, Some(Decider::Person)) => {}
        }
    }
    if alone > limits.autonomy.max_autonomous_decisions_per_feature {
        problems.push(format!(
            "agents took {alone} decisions alone; a person answers some, the limit is {}",
            limits.autonomy.max_autonomous_decisions_per_feature
        ));
    }
    problems
}

/// The rules of a feature brief document.
pub struct BriefRules;

impl Rules for BriefRules {
    fn validate(&self, document: &Value) -> Result<(), String> {
        let brief: Brief =
            serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
        if brief.title.chars().count() > 200 {
            return Err("the title has at most 200 characters".to_owned());
        }
        if brief.decisions.len() > MAX_DECISIONS || brief.tasks.len() > MAX_TASKS {
            return Err(format!(
                "a brief has at most {MAX_DECISIONS} decisions and {MAX_TASKS} tasks"
            ));
        }
        let mut seen = BTreeSet::new();
        for decision in &brief.decisions {
            if decision.id.is_empty() || !seen.insert(decision.id.as_str()) {
                return Err(format!(
                    "the decision id `{}` is empty or used twice",
                    decision.id
                ));
            }
            if !crate::limits::DECISION_CLASSES.contains(&decision.class.as_str()) {
                return Err(format!(
                    "decision `{}` has the unknown class `{}`",
                    decision.id, decision.class
                ));
            }
            if decision.options.len() > MAX_OPTIONS {
                return Err(format!("a decision has at most {MAX_OPTIONS} options"));
            }
            if !(0.0..=1.0).contains(&decision.confidence) {
                return Err(format!(
                    "the confidence of `{}` is between 0 and 1",
                    decision.id
                ));
            }
            if let Some(answer) = &decision.answer
                && !decision.options.is_empty()
                && !decision
                    .options
                    .iter()
                    .any(|option| option.label == answer.choice)
            {
                return Err(format!(
                    "the answer to `{}` is not one of its options",
                    decision.id
                ));
            }
        }
        for (index, task) in brief.tasks.iter().enumerate() {
            if task.title.trim().is_empty() {
                return Err(format!("task {index} has no title"));
            }
            if !(-100..=100).contains(&task.priority) {
                return Err(format!(
                    "the priority of task {index} is between -100 and 100"
                ));
            }
            if task
                .depends_on
                .iter()
                .any(|dependency| *dependency as usize >= index)
            {
                return Err(format!(
                    "task {index} waits only for tasks listed before it"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn decision(class: &str) -> Decision {
        Decision {
            id: "d1".to_owned(),
            class: class.to_owned(),
            question: "?".to_owned(),
            options: vec![],
            confidence: 1.0,
            paths: vec![],
            answer: None,
        }
    }

    fn brief(decisions: Vec<Decision>) -> Brief {
        Brief {
            title: "Login".to_owned(),
            decisions,
            tasks: vec![BriefTask {
                title: "a".to_owned(),
                description: String::new(),
                priority: 0,
                depends_on: vec![],
                paths: vec![],
            }],
            ..Brief::default()
        }
    }

    #[test]
    fn a_naming_decision_with_one_option_is_taken_alone() {
        let limits = Limits::default();
        let d = decision("naming_and_layout");
        let b = brief(vec![d.clone()]);
        assert_eq!(evaluate(&limits, &b, &d).level, Autonomy::Autonomous);
    }

    #[test]
    fn paths_raise_a_decision_declared_autonomous() {
        let limits = Limits::default();
        let mut d = decision("naming_and_layout");
        d.paths = vec!["migrations/0001_x.sql".to_owned()];
        let evaluation = evaluate(&limits, &brief(vec![]), &d);
        assert_eq!(evaluation.level, Autonomy::Ask);
        assert!(
            evaluation
                .reasons
                .iter()
                .any(|reason| reason.contains("data_model"))
        );
        d.paths = vec!["src/secrets/vault.rs".to_owned()];
        assert_eq!(
            evaluate(&limits, &brief(vec![]), &d).level,
            Autonomy::AskAlways
        );
    }

    #[test]
    fn low_confidence_and_many_options_ask() {
        let limits = Limits::default();
        let mut d = decision("naming_and_layout");
        d.confidence = 0.5;
        assert_eq!(evaluate(&limits, &brief(vec![]), &d).level, Autonomy::Ask);
        let mut d = decision("naming_and_layout");
        let option = |label: &str| DecisionOption {
            label: label.to_owned(),
            summary: String::new(),
            tradeoffs: String::new(),
            recommended: false,
        };
        d.options = vec![option("a"), option("b")];
        assert_eq!(
            evaluate(&limits, &brief(vec![]), &d).level,
            Autonomy::RecommendProceed
        );
        d.options = vec![option("a"), option("b"), option("c"), option("d")];
        assert_eq!(evaluate(&limits, &brief(vec![]), &d).level, Autonomy::Ask);
    }

    #[test]
    fn a_brief_materializes_only_when_asks_have_a_persons_answer() {
        let limits = Limits::default();
        let mut d = decision("data_model");
        let b = brief(vec![d.clone()]);
        let problems = check_materializable(&limits, &b);
        assert!(
            problems.iter().any(|p| p.contains("needs a person")),
            "{problems:?}"
        );
        d.answer = Some(Answer {
            choice: "x".to_owned(),
            by: Decider::Agent,
            rationale: String::new(),
        });
        assert!(!check_materializable(&limits, &brief(vec![d.clone()])).is_empty());
        d.answer = Some(Answer {
            choice: "x".to_owned(),
            by: Decider::Person,
            rationale: String::new(),
        });
        assert!(check_materializable(&limits, &brief(vec![d])).is_empty());
    }

    #[test]
    fn an_unanswered_decision_of_any_level_blocks() {
        let b = brief(vec![decision("naming_and_layout")]);
        assert!(!check_materializable(&Limits::default(), &b).is_empty());
    }

    #[test]
    fn the_rules_catch_bad_briefs() {
        let ok = serde_json::to_value(brief(vec![decision("naming_and_layout")])).unwrap();
        assert!(BriefRules.validate(&ok).is_ok());
        let bad_class = json!({"decisions": [{"id": "a", "class": "nope", "question": "?"}]});
        assert!(BriefRules.validate(&bad_class).is_err());
        let forward = json!({"tasks": [{"title": "a", "depends_on": [0]}]});
        assert!(BriefRules.validate(&forward).is_err());
        let dup = json!({"decisions": [
            {"id": "a", "class": "dependency", "question": "?"},
            {"id": "a", "class": "dependency", "question": "?"}]});
        assert!(BriefRules.validate(&dup).is_err());
    }
}
