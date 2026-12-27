//! Loops: what one attempt does, as a versioned document (kind `loop`) and a
//! pure engine that says what comes next.
//!
//! A flow step creates a task for an agent with a duty; a loop is what that
//! agent's single attempt does once it holds the lease. A loop is an ordered
//! list of **modules**, each a declarative step: run the harness, or run the
//! repository's checks. A module may wait for a person (a **gate**) and says
//! what a failure does, so a bounded repeat such as "fix the failing check"
//! is a `back` with a cap. Modules hold no commands: the runner only does
//! what its own configuration already permits.
//!
//! An attempt pins the loop revision it started with. The runner asks
//! [`next`] after every module.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::versioning::Rules;

/// Most modules in a loop.
pub const MAX_MODULES: usize = 20;
/// Most times a failure may send the attempt back.
pub const MAX_BACK_ROUNDS: u32 = 10;
/// The name of the loop that reproduces what an attempt always did.
pub const STANDARD: &str = "standard";

/// What a module does.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleKind {
    /// Runs the harness on the task, with the failure of the last checks.
    Harness,
    /// Runs the repository's `[[checks]]`.
    Checks,
}

/// Whether a person approves before a module starts.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// The module starts at once.
    #[default]
    Auto,
    /// The attempt waits for an approval.
    Approval,
}

/// What a failed module does.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum OnFailure {
    /// The attempt ends and releases the task.
    #[default]
    Stop,
    /// The attempt returns to an earlier module, at most `max` times in all.
    Back {
        /// The module to return to.
        to: String,
        /// How many times.
        max: u32,
    },
}

/// One module.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    /// Its id, unique in the loop.
    pub id: String,
    /// What it does.
    pub kind: ModuleKind,
    /// Whether a person approves before it starts.
    #[serde(default)]
    pub gate: Gate,
    /// What a failure does.
    #[serde(default)]
    pub on_failure: OnFailure,
}

/// The loop document.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Loop {
    /// What the loop is for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The modules, in order.
    pub modules: Vec<Module>,
}

impl Loop {
    /// Reads a stored document, or `None` when it does not hold.
    pub fn from_document(document: &Value) -> Option<Self> {
        serde_json::from_value(document.clone()).ok()
    }

    /// The loop as a document.
    pub fn to_document(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The position of the module with `id`.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.modules.iter().position(|module| module.id == id)
    }

    /// The loop every attempt ran before loops existed: the harness, the
    /// checks, and up to `fix_rounds` returns to the harness when a check
    /// fails. Without checks, the harness alone.
    pub fn standard(fix_rounds: u32, with_checks: bool) -> Self {
        let mut modules = vec![Module {
            id: "work".to_owned(),
            kind: ModuleKind::Harness,
            gate: Gate::Auto,
            on_failure: OnFailure::Stop,
        }];
        if with_checks {
            modules.push(Module {
                id: "verify".to_owned(),
                kind: ModuleKind::Checks,
                gate: Gate::Auto,
                on_failure: OnFailure::Back {
                    to: "work".to_owned(),
                    max: fix_rounds,
                },
            });
        }
        Self {
            description: "The harness, then the checks, fixing failures in further rounds."
                .to_owned(),
            modules,
        }
    }
}

/// What happened to the module that was running.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// It did its work (the checks passed).
    Succeeded,
    /// It failed (a check failed).
    Failed,
}

/// What an attempt does next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Run the module at this position.
    Run(usize),
    /// Wait for a person to approve the module at this position.
    AwaitApproval(usize),
    /// Every module is done: propose the work.
    Finish,
    /// A failure with nothing left to try: release the task.
    Stop,
}

/// Where an attempt is: the module it ran last and how many times each
/// module sent it back.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct State {
    /// The position of the module that ran last.
    pub position: usize,
    /// Returns made so far, by the position of the module that sent it back.
    pub returns: Vec<u32>,
}

/// The first outcome of a loop.
pub fn start(def: &Loop) -> Outcome {
    enter(def, 0)
}

fn enter(def: &Loop, position: usize) -> Outcome {
    match def.modules.get(position) {
        Some(module) if module.gate == Gate::Approval => Outcome::AwaitApproval(position),
        Some(_) => Outcome::Run(position),
        None => Outcome::Finish,
    }
}

/// What follows the module at `state.position` ending with `event`. Counts
/// the return a failure makes in `state`.
pub fn next(def: &Loop, state: &mut State, event: Event) -> Outcome {
    let position = state.position;
    match event {
        Event::Succeeded => enter(def, position + 1),
        Event::Failed => match def.modules.get(position).map(|module| &module.on_failure) {
            Some(OnFailure::Back { to, max }) => {
                if state.returns.len() <= position {
                    state.returns.resize(position + 1, 0);
                }
                if state.returns[position] >= *max {
                    return Outcome::Stop;
                }
                match def.position(to) {
                    Some(target) => {
                        state.returns[position] += 1;
                        enter(def, target)
                    }
                    None => Outcome::Stop,
                }
            }
            _ => Outcome::Stop,
        },
    }
}

/// The rules of a loop document.
pub struct LoopRules;

impl Rules for LoopRules {
    fn validate(&self, document: &Value) -> Result<(), String> {
        let def: Loop =
            serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
        if def.modules.is_empty() || def.modules.len() > MAX_MODULES {
            return Err(format!("a loop has 1 to {MAX_MODULES} modules"));
        }
        if def.description.chars().count() > 500 {
            return Err("the description has at most 500 characters".to_owned());
        }
        if def.modules[0].kind != ModuleKind::Harness {
            return Err("the first module runs the harness: checks need work to check".to_owned());
        }
        let mut seen = BTreeSet::new();
        for (index, module) in def.modules.iter().enumerate() {
            let id = &module.id;
            if id.is_empty()
                || id.len() > 32
                || !id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
            {
                return Err(format!(
                    "`{id}` is not a module id (lower-case words, at most 32)"
                ));
            }
            if !seen.insert(id.as_str()) {
                return Err(format!("the module id `{id}` is used twice"));
            }
            if let OnFailure::Back { to, max } = &module.on_failure {
                if *max > MAX_BACK_ROUNDS {
                    return Err(format!(
                        "module `{id}` goes back at most {MAX_BACK_ROUNDS} times"
                    ));
                }
                let earlier = def.modules[..index]
                    .iter()
                    .any(|candidate| &candidate.id == to);
                if !earlier {
                    return Err(format!(
                        "module `{id}` goes back to `{to}`, which is not an earlier module"
                    ));
                }
            }
        }
        Ok(())
    }

    /// An inner scope keeps every module of the outer one, never lowers a
    /// gate, and never raises a cap on returns; it may add modules and gates.
    fn narrows(&self, outer: &Value, inner: &Value) -> Result<(), String> {
        let (Some(outer), Some(inner)) = (Loop::from_document(outer), Loop::from_document(inner))
        else {
            return Ok(());
        };
        for module in &outer.modules {
            let Some(kept) = inner.modules.iter().find(|m| m.id == module.id) else {
                return Err(format!(
                    "module `{}` of the outer loop cannot be removed",
                    module.id
                ));
            };
            if kept.kind != module.kind {
                return Err(format!("module `{}` cannot change its kind", module.id));
            }
            if kept.gate < module.gate {
                return Err(format!("module `{}` cannot lose its gate", module.id));
            }
            if let (OnFailure::Back { max: outer_max, .. }, OnFailure::Back { max: inner_max, .. }) =
                (&module.on_failure, &kept.on_failure)
                && inner_max > outer_max
            {
                return Err(format!(
                    "module `{}` cannot go back more than {outer_max} times",
                    module.id
                ));
            }
            if matches!(module.on_failure, OnFailure::Stop)
                && matches!(kept.on_failure, OnFailure::Back { .. })
            {
                return Err(format!("module `{}` cannot start going back", module.id));
            }
        }
        Ok(())
    }
}

/// Verifies that `edited`, which replaces the loop `pinned` for the rest of an
/// attempt, is a valid loop and keeps every gate of the pinned one: a person
/// editing a running attempt may add, skip, and reorder modules, never open
/// a gate that someone closed.
pub fn check_edit(pinned: &Value, edited: &Value) -> Result<(), String> {
    LoopRules.validate(edited)?;
    let (Some(pinned), Some(edited)) = (Loop::from_document(pinned), Loop::from_document(edited))
    else {
        return Err("the loop does not read".to_owned());
    };
    for module in pinned.modules.iter().filter(|m| m.gate == Gate::Approval) {
        let kept = edited
            .modules
            .iter()
            .any(|m| m.id == module.id && m.gate == Gate::Approval);
        if !kept {
            return Err(format!("the gate of module `{}` must stay", module.id));
        }
    }
    Ok(())
}

/// The loops a deployment starts with, as `(name, description, document)`.
pub fn built_in() -> Vec<(&'static str, &'static str, Loop)> {
    let gated = {
        let mut def = Loop::standard(2, true);
        def.modules[1].gate = Gate::Approval;
        def
    };
    vec![
        (
            STANDARD,
            "The harness, then the repository's checks, fixing failures in up to two more rounds.",
            Loop::standard(2, true),
        ),
        (
            "checked-by-a-person",
            "Like standard, but a person approves before the checks run.",
            gated,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn standard_runs_work_then_verify_then_finishes() {
        let def = Loop::standard(2, true);
        let mut state = State::default();
        assert_eq!(start(&def), Outcome::Run(0));
        state.position = 0;
        assert_eq!(next(&def, &mut state, Event::Succeeded), Outcome::Run(1));
        state.position = 1;
        assert_eq!(next(&def, &mut state, Event::Succeeded), Outcome::Finish);
    }

    #[test]
    fn a_failed_check_returns_to_work_up_to_the_cap() {
        let def = Loop::standard(2, true);
        let mut state = State {
            position: 1,
            ..State::default()
        };
        assert_eq!(next(&def, &mut state, Event::Failed), Outcome::Run(0));
        assert_eq!(next(&def, &mut state, Event::Failed), Outcome::Run(0));
        assert_eq!(next(&def, &mut state, Event::Failed), Outcome::Stop);
    }

    #[test]
    fn without_checks_the_harness_alone_finishes() {
        let def = Loop::standard(2, false);
        let mut state = State::default();
        assert_eq!(next(&def, &mut state, Event::Succeeded), Outcome::Finish);
    }

    #[test]
    fn a_gate_waits_for_approval() {
        let mut def = Loop::standard(2, true);
        def.modules[1].gate = Gate::Approval;
        let mut state = State::default();
        assert_eq!(
            next(&def, &mut state, Event::Succeeded),
            Outcome::AwaitApproval(1)
        );
    }

    #[test]
    fn built_in_loops_are_valid() {
        for (_, _, def) in built_in() {
            LoopRules.validate(&def.to_document()).expect("valid");
        }
    }

    #[test]
    fn rejects_a_loop_that_starts_with_checks_or_goes_back_forward() {
        let checks_first = json!({"modules": [{"id": "verify", "kind": "checks"}]});
        assert!(LoopRules.validate(&checks_first).is_err());
        let forward = json!({"modules": [
            {"id": "work", "kind": "harness", "on_failure": {"action": "back", "to": "later", "max": 1}},
            {"id": "later", "kind": "checks"}
        ]});
        assert!(LoopRules.validate(&forward).is_err());
        let duplicate = json!({"modules": [
            {"id": "a", "kind": "harness"}, {"id": "a", "kind": "checks"}
        ]});
        assert!(LoopRules.validate(&duplicate).is_err());
    }

    #[test]
    fn an_inner_scope_cannot_remove_a_gate_or_raise_a_cap() {
        let outer = checked().to_document();
        let mut ungated = checked();
        ungated.modules[1].gate = Gate::Auto;
        assert!(LoopRules.narrows(&outer, &ungated.to_document()).is_err());
        let mut more = checked();
        more.modules[1].on_failure = OnFailure::Back {
            to: "work".to_owned(),
            max: 5,
        };
        assert!(LoopRules.narrows(&outer, &more.to_document()).is_err());
        let mut fewer = checked();
        fewer.modules[1].on_failure = OnFailure::Back {
            to: "work".to_owned(),
            max: 1,
        };
        assert!(LoopRules.narrows(&outer, &fewer.to_document()).is_ok());
        let removed = Loop::standard(2, false).to_document();
        assert!(LoopRules.narrows(&outer, &removed).is_err());
    }

    #[test]
    fn an_edit_may_reorder_and_add_but_keeps_gates() {
        let pinned = checked().to_document();
        let mut more = checked();
        more.modules.push(Module {
            id: "again".to_owned(),
            kind: ModuleKind::Harness,
            gate: Gate::Auto,
            on_failure: OnFailure::Stop,
        });
        assert!(check_edit(&pinned, &more.to_document()).is_ok());
        let mut open = checked();
        open.modules[1].gate = Gate::Auto;
        assert!(check_edit(&pinned, &open.to_document()).is_err());
        assert!(check_edit(&pinned, &json!({"modules": []})).is_err());
    }

    fn checked() -> Loop {
        let mut def = Loop::standard(2, true);
        def.modules[1].gate = Gate::Approval;
        def
    }
}
