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

use rand::{Rng, SeedableRng, rngs::StdRng};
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

/// A change a failing attempt makes to itself: once the attempt went back
/// `after_failures` times, a person approves before `gate_before` runs again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Adapt {
    /// Returns made so far, from 1.
    pub after_failures: u32,
    /// The module that then waits for approval.
    pub gate_before: String,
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
    /// What the attempt changes about itself as it fails.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adapt: Vec<Adapt>,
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
            adapt: Vec::new(),
        }
    }

    /// Whether the module `id` waits for approval because the attempt went
    /// back `failures` times.
    pub fn adapted_gate(&self, id: &str, failures: u32) -> bool {
        self.adapt
            .iter()
            .any(|rule| rule.gate_before == id && failures >= rule.after_failures)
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
        // The document named `selection` says which loop a task gets.
        if document.get("modules").is_none()
            && ["pin", "forbid", "default", "rules"]
                .iter()
                .any(|key| document.get(key).is_some())
        {
            return validate_selection(document);
        }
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
        if def.adapt.len() > 10 {
            return Err("a loop has at most 10 adaptations".to_owned());
        }
        for rule in &def.adapt {
            if !(1..=MAX_BACK_ROUNDS).contains(&rule.after_failures) {
                return Err(format!(
                    "an adaptation waits for 1 to {MAX_BACK_ROUNDS} failures"
                ));
            }
            if def.position(&rule.gate_before).is_none() {
                return Err(format!(
                    "an adaptation gates `{}`, which is not a module",
                    rule.gate_before
                ));
            }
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
        if let (Some(outer), Some(inner)) = (
            serde_json::from_value::<Selection>(outer.clone())
                .ok()
                .filter(|_| outer.get("modules").is_none()),
            serde_json::from_value::<Selection>(inner.clone())
                .ok()
                .filter(|_| inner.get("modules").is_none()),
        ) {
            // An inner scope may forbid more, never allow what is forbidden.
            return match outer
                .forbid
                .iter()
                .find(|name| !inner.forbid.contains(name))
            {
                Some(name) => Err(format!("the loop `{name}` is forbidden above and stays so")),
                None => Ok(()),
            };
        }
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

/// When a rule of a selection applies. Every field given must hold.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// The task's kind (`work`, `plan`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A tag the task carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The description is at least this long, in characters: a rough size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_description_chars: Option<usize>,
    /// The task's priority is at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_priority: Option<i32>,
}

/// One rule: a condition and the loop it picks.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SelectRule {
    /// When it applies.
    #[serde(default)]
    pub when: When,
    /// The loop it picks.
    #[serde(rename = "loop")]
    pub loop_name: String,
    /// What to say about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The document named `selection`: which loop a task gets. Policy comes
/// first: `pin` wins, `forbid` removes loops from every later choice. Then
/// the first rule that applies, then `default`, then `standard`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    /// The loop every task gets, whatever the rules say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// Loops no task gets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbid: Vec<String>,
    /// The loop when no rule applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// The rules, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SelectRule>,
}

impl Selection {
    /// Every loop name the selection mentions.
    pub fn names(&self) -> BTreeSet<&str> {
        self.pin
            .iter()
            .chain(&self.default)
            .map(String::as_str)
            .chain(self.rules.iter().map(|rule| rule.loop_name.as_str()))
            .collect()
    }
}

/// What analytics knows of a loop: the Beta of the chance its attempts are
/// integrated, with the attempts that make it evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    /// The loop's name.
    pub name: String,
    /// Successes, weighted, plus one.
    pub alpha: f64,
    /// Failures, weighted, plus one.
    pub beta: f64,
    /// Whether enough attempts stand behind it.
    pub sufficient: bool,
}

/// What a selection looks at.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Features {
    /// The task's kind.
    pub kind: String,
    /// The task's tags.
    pub tags: Vec<String>,
    /// Characters in the task's description.
    pub description_chars: usize,
    /// The task's priority.
    pub priority: i32,
}

/// The loop chosen and why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choice {
    /// Whether policy pinned it: nothing overrules a pin.
    pub pinned: bool,
    /// The loop's name.
    pub name: String,
    /// Why, in order.
    pub reasons: Vec<String>,
}

impl When {
    fn holds(&self, features: &Features) -> bool {
        self.kind.as_ref().is_none_or(|kind| *kind == features.kind)
            && self
                .tag
                .as_ref()
                .is_none_or(|tag| features.tags.contains(tag))
            && self
                .min_description_chars
                .is_none_or(|min| features.description_chars >= min)
            && self.min_priority.is_none_or(|min| features.priority >= min)
    }
}

/// Which loop a task gets. `available` says whether a loop of that name
/// exists and may run; a pinned, matched, or default loop that is not
/// available, or is forbidden, is skipped and the reason says so.
pub fn select_loop(
    features: &Features,
    selection: Option<&Selection>,
    available: impl Fn(&str) -> bool,
) -> Choice {
    let mut reasons = Vec::new();
    let default = || Choice {
        pinned: false,
        name: STANDARD.to_owned(),
        reasons: Vec::new(),
    };
    let Some(selection) = selection else {
        let mut choice = default();
        choice
            .reasons
            .push("no selection is set: the standard loop".to_owned());
        return choice;
    };
    let usable = |name: &str, reasons: &mut Vec<String>| {
        if selection.forbid.iter().any(|forbidden| forbidden == name) {
            reasons.push(format!("`{name}` is forbidden"));
            false
        } else if !available(name) {
            reasons.push(format!("`{name}` is not available"));
            false
        } else {
            true
        }
    };
    if let Some(pin) = &selection.pin
        && usable(pin, &mut reasons)
    {
        reasons.push(format!("`{pin}` is pinned by policy"));
        return Choice {
            pinned: true,
            name: pin.clone(),
            reasons,
        };
    }
    for rule in &selection.rules {
        if rule.when.holds(features) && usable(&rule.loop_name, &mut reasons) {
            reasons.push(
                rule.reason
                    .clone()
                    .unwrap_or_else(|| format!("a rule picks `{}`", rule.loop_name)),
            );
            return Choice {
                pinned: false,
                name: rule.loop_name.clone(),
                reasons,
            };
        }
    }
    if let Some(name) = &selection.default
        && usable(name, &mut reasons)
    {
        reasons.push(format!("no rule applied: the default `{name}`"));
        return Choice {
            pinned: false,
            name: name.clone(),
            reasons,
        };
    }
    reasons.push("no rule applied: the standard loop".to_owned());
    Choice {
        pinned: false,
        name: STANDARD.to_owned(),
        reasons,
    }
}

/// Lets analytics choose among the loops policy allows: Thompson sampling,
/// each loop drawing its chance of success from its Beta, the best draw
/// winning, so a loop with little evidence still gets tried. A pin wins
/// outright; a forbidden or unavailable loop is never drawn; fewer than two
/// loops with evidence leave `choice` as the rules made it.
pub fn sample_choice(
    choice: Choice,
    selection: Option<&Selection>,
    advice: &[Advice],
    available: impl Fn(&str) -> bool,
    seed: u64,
) -> Choice {
    if choice.pinned {
        return choice;
    }
    let allowed: Vec<&Advice> = advice
        .iter()
        .filter(|entry| {
            available(&entry.name)
                && !selection.is_some_and(|selection| selection.forbid.contains(&entry.name))
        })
        .collect();
    if allowed.len() < 2 || !allowed.iter().any(|entry| entry.sufficient) {
        return choice;
    }
    let mut rng = StdRng::seed_from_u64(seed);
    let mut best: Option<(&Advice, f64)> = None;
    for entry in allowed {
        let (a, b) = (gamma(&mut rng, entry.alpha), gamma(&mut rng, entry.beta));
        let draw = if a + b > 0.0 { a / (a + b) } else { 0.0 };
        if best.is_none_or(|(_, top)| draw > top) {
            best = Some((entry, draw));
        }
    }
    let Some((entry, draw)) = best else {
        return choice;
    };
    let mut reasons = choice.reasons;
    reasons.push(format!(
        "analytics: `{}` drew a {:.0}% chance of success",
        entry.name,
        draw * 100.0
    ));
    Choice {
        pinned: false,
        name: entry.name.clone(),
        reasons,
    }
}

fn normal(rng: &mut StdRng) -> f64 {
    let u: f64 = rng.gen_range(f64::EPSILON..1.0);
    let v: f64 = rng.r#gen();
    (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
}

/// A Gamma(`shape`, 1) draw (Marsaglia–Tsang).
fn gamma(rng: &mut StdRng, shape: f64) -> f64 {
    if shape <= 0.0 {
        return 0.0;
    }
    if shape < 1.0 {
        let u: f64 = rng.gen_range(f64::EPSILON..1.0);
        return gamma(rng, shape + 1.0) * u.powf(1.0 / shape);
    }
    let d = shape - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();
    loop {
        let x = normal(rng);
        let v = (1.0 + c * x).powi(3);
        if v <= 0.0 {
            continue;
        }
        let u: f64 = rng.gen_range(f64::EPSILON..1.0);
        if u.ln() < 0.5 * x * x + d - d * v + d * v.ln() {
            return d * v;
        }
    }
}

fn validate_selection(document: &Value) -> Result<(), String> {
    let selection: Selection =
        serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
    if selection.rules.len() > 50 {
        return Err("a selection has at most 50 rules".to_owned());
    }
    for name in selection
        .names()
        .into_iter()
        .chain(selection.forbid.iter().map(String::as_str))
    {
        if name.is_empty() || name.len() > 64 {
            return Err(format!("`{name}` is not a loop name"));
        }
    }
    if let Some(pin) = &selection.pin
        && selection.forbid.contains(pin)
    {
        return Err(format!("`{pin}` is both pinned and forbidden"));
    }
    Ok(())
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
    fn repeated_failures_gate_a_module() {
        let mut def = Loop::standard(3, true);
        def.adapt.push(Adapt {
            after_failures: 2,
            gate_before: "work".to_owned(),
        });
        LoopRules.validate(&def.to_document()).expect("valid");
        assert!(!def.adapted_gate("work", 1));
        assert!(def.adapted_gate("work", 2));
        assert!(!def.adapted_gate("verify", 5));
        def.adapt[0].gate_before = "nowhere".to_owned();
        assert!(LoopRules.validate(&def.to_document()).is_err());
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

    fn advice(name: &str, wins: f64, losses: f64) -> Advice {
        Advice {
            name: name.to_owned(),
            alpha: 1.0 + wins,
            beta: 1.0 + losses,
            sufficient: true,
        }
    }

    #[test]
    fn analytics_favours_the_loop_that_succeeds_and_never_overrules_policy() {
        let base = select_loop(&features(), None, |_| true);
        let advice = [advice("standard", 2.0, 60.0), advice("quick", 60.0, 2.0)];
        let wins = (0..50)
            .filter(|seed| {
                sample_choice(base.clone(), None, &advice, |_| true, *seed).name == "quick"
            })
            .count();
        assert!(wins >= 48, "{wins}");
        let forbidden = selection(json!({"forbid": ["quick"]}));
        let choice = sample_choice(base.clone(), Some(&forbidden), &advice, |_| true, 1);
        assert_eq!(choice.name, "standard", "only one loop is left to draw");
        let pinned = selection(json!({"pin": "standard"}));
        let choice = select_loop(&features(), Some(&pinned), |_| true);
        let choice = sample_choice(choice, Some(&pinned), &advice, |_| true, 1);
        assert_eq!(choice.name, "standard");
        assert!(choice.pinned);
    }

    #[test]
    fn without_evidence_the_rules_decide() {
        let base = select_loop(&features(), None, |_| true);
        let mut thin = [advice("standard", 0.0, 0.0), advice("quick", 1.0, 0.0)];
        thin.iter_mut().for_each(|entry| entry.sufficient = false);
        assert_eq!(sample_choice(base.clone(), None, &thin, |_| true, 3), base);
        assert_eq!(sample_choice(base.clone(), None, &[], |_| true, 3), base);
    }

    fn features() -> Features {
        Features {
            kind: "work".to_owned(),
            tags: vec!["security".to_owned()],
            description_chars: 1200,
            priority: 0,
        }
    }

    fn selection(document: serde_json::Value) -> Selection {
        serde_json::from_value(document).expect("a selection")
    }

    #[test]
    fn without_a_selection_the_standard_loop_is_chosen() {
        let choice = select_loop(&features(), None, |_| true);
        assert_eq!(choice.name, "standard");
    }

    #[test]
    fn the_first_rule_that_applies_wins_and_says_why() {
        let selection = selection(json!({"rules": [
            {"when": {"tag": "docs"}, "loop": "quick"},
            {"when": {"tag": "security", "min_description_chars": 1000}, "loop": "checked-by-a-person",
             "reason": "security work of some size"}
        ]}));
        let choice = select_loop(&features(), Some(&selection), |_| true);
        assert_eq!(choice.name, "checked-by-a-person");
        assert_eq!(choice.reasons, ["security work of some size"]);
    }

    #[test]
    fn policy_wins_over_rules_and_forbidding_skips_a_loop() {
        let pinned = selection(json!({"pin": "checked-by-a-person",
            "rules": [{"loop": "quick"}]}));
        assert_eq!(
            select_loop(&features(), Some(&pinned), |_| true).name,
            "checked-by-a-person"
        );
        let forbidden = selection(json!({"forbid": ["quick"], "default": "standard",
            "rules": [{"loop": "quick"}]}));
        let choice = select_loop(&features(), Some(&forbidden), |_| true);
        assert_eq!(choice.name, "standard");
        assert!(
            choice
                .reasons
                .iter()
                .any(|reason| reason.contains("forbidden"))
        );
    }

    #[test]
    fn an_unavailable_loop_falls_back_to_the_standard_one() {
        let selection = selection(json!({"rules": [{"loop": "missing"}]}));
        let choice = select_loop(&features(), Some(&selection), |name| name == "standard");
        assert_eq!(choice.name, "standard");
    }

    #[test]
    fn a_selection_validates_and_an_inner_one_cannot_unforbid() {
        let outer = json!({"forbid": ["quick"]});
        assert!(LoopRules.validate(&outer).is_ok());
        assert!(
            LoopRules
                .validate(&json!({"pin": "a", "forbid": ["a"]}))
                .is_err()
        );
        assert!(
            LoopRules
                .narrows(&outer, &json!({"default": "standard"}))
                .is_err()
        );
        assert!(
            LoopRules
                .narrows(&outer, &json!({"forbid": ["quick", "x"]}))
                .is_ok()
        );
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
