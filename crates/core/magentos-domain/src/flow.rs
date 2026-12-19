//! Flows: the steps a goal goes through, as a versioned document (kind
//! `flow`) and a pure engine that says what comes next.
//!
//! A flow is a list of steps. Each step names the **duty** that does it, the
//! **kind** of task it creates (`design`, `plan`, `orchestrate`, or `work`),
//! whether a person approves before it starts, and what happens when it
//! fails. Testing and review of a change stay where they are: the
//! verification settings create them for every change a `work` step proposes.
//!
//! A run pins the flow document it started with, so editing a flow never
//! changes a run in flight. Storage applies what [`next`] decides in the
//! transaction that finishes a step.

use std::collections::BTreeSet;

use magentos_contracts::{TaskKind, validate_duty};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::versioning::Rules;

/// Most steps in a flow.
pub const MAX_STEPS: usize = 20;

/// Whether a person approves before a step starts.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// The step starts at once.
    #[default]
    Auto,
    /// The step waits for a person with `io.magentos.document.manage` or
    /// `io.magentos.task.create` on the root task.
    Approval,
}

/// What a failed step does.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum OnFailure {
    /// The run stops, for a person to decide.
    #[default]
    Stop,
    /// The step is tried again, `max` times in all.
    Retry {
        /// Tries in all, 2 to 5.
        max: u32,
    },
    /// The run goes back to an earlier step, by id.
    Back {
        /// The step to return to.
        to: String,
    },
}

/// One step.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// Its id, unique in the flow.
    pub id: String,
    /// The duty that does it.
    pub duty: String,
    /// The kind of task it creates.
    pub kind: String,
    /// The title of that task, with `{title}` for the root task's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Whether a person approves before it starts.
    #[serde(default)]
    pub gate: Gate,
    /// What a failure does.
    #[serde(default)]
    pub on_failure: OnFailure,
}

/// The flow document.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    /// What the flow is for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

impl Flow {
    /// Reads a stored document, or `None` when it does not hold.
    pub fn from_document(document: &Value) -> Option<Self> {
        serde_json::from_value(document.clone()).ok()
    }

    /// The flow as a document.
    pub fn to_document(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The position of the step with `id`.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.steps.iter().position(|step| step.id == id)
    }
}

/// What happened to the step that was running.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// Its task completed.
    Succeeded,
    /// Its task failed or was cancelled.
    Failed,
}

/// What a run does next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Start the step at this position.
    Start(usize),
    /// Wait for a person to approve the step at this position.
    AwaitApproval(usize),
    /// Every step is done.
    Finish,
    /// The run stops for a person to decide.
    Stop,
}

/// What follows the finished step `step`, its `attempt` counting from 1.
pub fn next(flow: &Flow, step: usize, attempt: u32, event: Event) -> Outcome {
    let enter = |position: usize| match flow.steps.get(position) {
        Some(candidate) if candidate.gate == Gate::Approval => Outcome::AwaitApproval(position),
        Some(_) => Outcome::Start(position),
        None => Outcome::Finish,
    };
    match event {
        Event::Succeeded => enter(step + 1),
        Event::Failed => match flow.steps.get(step).map(|step| &step.on_failure) {
            Some(OnFailure::Retry { max }) if attempt < *max => Outcome::Start(step),
            Some(OnFailure::Back { to }) => flow.position(to).map_or(Outcome::Stop, enter),
            _ => Outcome::Stop,
        },
    }
}

/// The title of a step's task.
pub fn step_title(step: &Step, root_title: &str) -> String {
    match &step.title {
        Some(title) => title.replace("{title}", root_title),
        None => format!("{}: {root_title}", step.id),
    }
}

/// The rules of a flow document.
pub struct FlowRules;

impl Rules for FlowRules {
    fn validate(&self, document: &Value) -> Result<(), String> {
        let flow: Flow =
            serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
        if flow.steps.is_empty() || flow.steps.len() > MAX_STEPS {
            return Err(format!("a flow has 1 to {MAX_STEPS} steps"));
        }
        if flow.description.chars().count() > 500 {
            return Err("the description has at most 500 characters".to_owned());
        }
        let mut seen = BTreeSet::new();
        for (index, step) in flow.steps.iter().enumerate() {
            if step.id.is_empty()
                || step.id.len() > 32
                || !step
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            {
                return Err(format!(
                    "`{}` is not a step id (lower-case words, at most 32)",
                    step.id
                ));
            }
            if !seen.insert(step.id.as_str()) {
                return Err(format!("the step id `{}` is used twice", step.id));
            }
            validate_duty(&step.duty).map_err(|error| error.to_string())?;
            let Some(kind) = TaskKind::parse(&step.kind) else {
                return Err(format!(
                    "step `{}` names the unknown kind `{}`",
                    step.id, step.kind
                ));
            };
            if !matches!(
                kind,
                TaskKind::Design | TaskKind::Plan | TaskKind::Orchestrate | TaskKind::Work
            ) {
                return Err(format!(
                    "step `{}` is a `{}` task: tests and reviews of a change are created by the verification settings, not by a flow",
                    step.id, step.kind
                ));
            }
            if let Some(title) = &step.title
                && (title.trim().is_empty() || title.chars().count() > 200)
            {
                return Err(format!(
                    "the title of step `{}` has 1 to 200 characters",
                    step.id
                ));
            }
            match &step.on_failure {
                OnFailure::Retry { max } if !(2..=5).contains(max) => {
                    return Err(format!("step `{}` retries 2 to 5 times in all", step.id));
                }
                OnFailure::Back { to } => {
                    let earlier = flow.steps[..index]
                        .iter()
                        .any(|candidate| &candidate.id == to);
                    if !earlier {
                        return Err(format!(
                            "step `{}` goes back to `{to}`, which is not an earlier step",
                            step.id
                        ));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The flows a deployment starts with, as `(name, description, document)`.
pub fn built_in() -> Vec<(&'static str, &'static str, Flow)> {
    use magentos_contracts::{DUTY_ARCHITECT, DUTY_COMPOSER, DUTY_DEVELOPER, DUTY_PLANNER};
    let step = |id: &str, duty: &str, kind: &str, title: Option<&str>, gate: Gate| Step {
        id: id.to_owned(),
        duty: duty.to_owned(),
        kind: kind.to_owned(),
        title: title.map(str::to_owned),
        gate,
        on_failure: OnFailure::Stop,
    };
    let build = |gate| step("build", DUTY_DEVELOPER, "work", Some("{title}"), gate);
    vec![
        (
            "solo",
            "One developer builds it. Tests and review follow each change as the verification settings say.",
            Flow {
                description: String::new(),
                steps: vec![build(Gate::Auto)],
            },
        ),
        (
            "plan-build",
            "A planner splits the goal into subtasks, then developers build them.",
            Flow {
                description: String::new(),
                steps: vec![
                    step(
                        "plan",
                        DUTY_PLANNER,
                        "plan",
                        Some("Plan: {title}"),
                        Gate::Auto,
                    ),
                    build(Gate::Auto),
                ],
            },
        ),
        (
            "design-plan-build",
            "An architect designs, a person approves, a planner splits, developers build.",
            Flow {
                description: String::new(),
                steps: vec![
                    step(
                        "design",
                        DUTY_ARCHITECT,
                        "design",
                        Some("Design: {title}"),
                        Gate::Auto,
                    ),
                    step(
                        "plan",
                        DUTY_PLANNER,
                        "plan",
                        Some("Plan: {title}"),
                        Gate::Approval,
                    ),
                    build(Gate::Approval),
                ],
            },
        ),
        (
            "feature",
            "A composer shapes the goal, an architect proposes options and asks where several are viable, a planner sizes the work, and a person approves before anything is built.",
            Flow {
                description: String::new(),
                steps: vec![
                    step(
                        "compose",
                        DUTY_COMPOSER,
                        "design",
                        Some("Shape: {title}"),
                        Gate::Auto,
                    ),
                    step(
                        "architect",
                        DUTY_ARCHITECT,
                        "design",
                        Some("Options: {title}"),
                        Gate::Auto,
                    ),
                    step(
                        "plan",
                        DUTY_PLANNER,
                        "plan",
                        Some("Plan: {title}"),
                        Gate::Approval,
                    ),
                    build(Gate::Approval),
                ],
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(steps: Vec<Step>) -> Flow {
        Flow {
            description: String::new(),
            steps,
        }
    }

    fn step(id: &str, gate: Gate, on_failure: OnFailure) -> Step {
        Step {
            id: id.to_owned(),
            duty: "developer".to_owned(),
            kind: "work".to_owned(),
            title: None,
            gate,
            on_failure,
        }
    }

    #[test]
    fn the_built_in_flows_are_valid() {
        for (name, _, flow) in built_in() {
            assert!(FlowRules.validate(&flow.to_document()).is_ok(), "{name}");
        }
    }

    #[test]
    fn success_moves_on_and_a_gate_waits() {
        let f = flow(vec![
            step("a", Gate::Auto, OnFailure::Stop),
            step("b", Gate::Approval, OnFailure::Stop),
        ]);
        assert_eq!(next(&f, 0, 1, Event::Succeeded), Outcome::AwaitApproval(1));
        assert_eq!(next(&f, 1, 1, Event::Succeeded), Outcome::Finish);
    }

    #[test]
    fn failure_retries_goes_back_or_stops() {
        let f = flow(vec![
            step("a", Gate::Auto, OnFailure::Stop),
            step("b", Gate::Auto, OnFailure::Retry { max: 2 }),
            step("c", Gate::Approval, OnFailure::Back { to: "a".to_owned() }),
        ]);
        assert_eq!(next(&f, 0, 1, Event::Failed), Outcome::Stop);
        assert_eq!(next(&f, 1, 1, Event::Failed), Outcome::Start(1));
        assert_eq!(next(&f, 1, 2, Event::Failed), Outcome::Stop);
        assert_eq!(next(&f, 2, 1, Event::Failed), Outcome::Start(0));
    }

    #[test]
    fn a_flow_must_hold() {
        let ok = flow(vec![step("a", Gate::Auto, OnFailure::Stop)]).to_document();
        assert!(FlowRules.validate(&ok).is_ok());
        let dup = flow(vec![
            step("a", Gate::Auto, OnFailure::Stop),
            step("a", Gate::Auto, OnFailure::Stop),
        ])
        .to_document();
        assert!(FlowRules.validate(&dup).is_err());
        let forward = flow(vec![
            step("a", Gate::Auto, OnFailure::Back { to: "b".to_owned() }),
            step("b", Gate::Auto, OnFailure::Stop),
        ])
        .to_document();
        assert!(FlowRules.validate(&forward).is_err());
        let mut bad_kind = flow(vec![step("a", Gate::Auto, OnFailure::Stop)]);
        bad_kind.steps[0].kind = "review".to_owned();
        assert!(FlowRules.validate(&bad_kind.to_document()).is_err());
        assert!(FlowRules.validate(&flow(vec![]).to_document()).is_err());
    }

    #[test]
    fn a_step_title_fills_in_the_root_title() {
        let mut s = step("plan", Gate::Auto, OnFailure::Stop);
        assert_eq!(step_title(&s, "Login"), "plan: Login");
        s.title = Some("Plan: {title}".to_owned());
        assert_eq!(step_title(&s, "Login"), "Plan: Login");
    }
}
