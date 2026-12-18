//! Guardrail evaluation: pure, no I/O.
//!
//! [`evaluate`] takes the guardrails in force and the facts of one moment and
//! returns a [`Decision`] with, for every guardrail, the result of every node
//! of its tree. The order of guardrails never changes the outcome: a denial
//! beats a requirement, which beats a warning.

use std::collections::BTreeMap;

use crate::verification::ApprovalCount;
use magentos_contracts::{
    CheckStatus, Condition, Effect, Guardrail, GuardrailActor, GuardrailSet, Moment,
};

/// What is known about the moment being judged.
#[derive(Clone, Debug)]
pub struct Facts {
    /// The moment.
    pub moment: Moment,
    /// The ref the change targets.
    pub target_ref: String,
    /// The paths the change touches (empty before it exists).
    pub paths: Vec<String>,
    /// How many lines the change adds and removes.
    pub lines_changed: u32,
    /// Who acts.
    pub actor: GuardrailActor,
    /// What each check reported; a check absent here is missing.
    pub checks: BTreeMap<String, CheckStatus>,
}

/// What a node of a tree found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeResult {
    /// The condition held.
    Matched,
    /// It did not.
    NotMatched,
    /// An earlier sibling settled the group, so it was not looked at.
    Skipped,
}

/// One node's result, by its path in the tree (`when`, `when.of[1]`, ...).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NodeOutcome {
    /// Where the node is.
    pub path: String,
    /// The node's kind (`all`, `path_matches`, ...).
    pub kind: &'static str,
    /// What it found.
    pub result: NodeResult,
}

/// What one guardrail did.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuleOutcome {
    /// The guardrail's name.
    pub name: String,
    /// Whether it applies at this moment.
    pub evaluated: bool,
    /// Whether its condition held.
    pub applied: bool,
    /// Its effect, when it applied.
    pub effect: Option<Effect>,
    /// Every node.
    pub nodes: Vec<NodeOutcome>,
}

/// The verdict.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// Nothing applies.
    Allow,
    /// Allowed, with these guardrails to mention.
    Warn(Vec<String>),
    /// Held until the approvals and checks are met.
    Require {
        /// The most approvals of any kind any applying guardrail asks for.
        approvals: u8,
        /// The most human approvals any applying guardrail asks for.
        humans: u8,
        /// The most agent approvals any applying guardrail asks for.
        agents: u8,
        /// The checks that must pass.
        checks: Vec<String>,
    },
    /// Refused, by these guardrails.
    Deny(Vec<String>),
}

/// The decision and how it came about.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decision {
    /// The verdict.
    pub verdict: Verdict,
    /// Every guardrail's outcome, in the order of the set.
    pub rules: Vec<RuleOutcome>,
}

/// Judges `facts` against `sets`, the guardrails of every scope in force.
pub fn evaluate(sets: &[&GuardrailSet], facts: &Facts) -> Decision {
    let rules: Vec<RuleOutcome> = sets
        .iter()
        .flat_map(|set| &set.guardrails)
        .map(|guardrail| evaluate_rule(guardrail, facts))
        .collect();
    let mut denied = Vec::new();
    let mut warned = Vec::new();
    let (mut approvals, mut humans, mut agents) = (0u8, 0u8, 0u8);
    let mut checks: Vec<String> = Vec::new();
    for rule in rules.iter().filter(|rule| rule.applied) {
        match &rule.effect {
            Some(Effect::Deny) => denied.push(rule.name.clone()),
            Some(Effect::Warn) => warned.push(rule.name.clone()),
            Some(Effect::RequireApproval {
                approvals: any,
                humans: human,
                agents: agent,
            }) => {
                approvals = approvals.max(*any);
                humans = humans.max(*human);
                agents = agents.max(*agent);
            }
            Some(Effect::RequireCheck { name }) if !checks.contains(name) => {
                checks.push(name.clone());
            }
            Some(Effect::RequireCheck { .. }) => {}
            None => {}
        }
    }
    let verdict = if !denied.is_empty() {
        Verdict::Deny(denied)
    } else if approvals > 0 || humans > 0 || agents > 0 || !checks.is_empty() {
        Verdict::Require {
            approvals,
            humans,
            agents,
            checks,
        }
    } else if !warned.is_empty() {
        Verdict::Warn(warned)
    } else {
        Verdict::Allow
    };
    Decision { verdict, rules }
}

/// What the approvals of a change lack to satisfy a requirement, said for a
/// person: `None` when they suffice.
///
/// The change needs `humans` approvals from operators, `agents` from agent
/// reviewers, and `approvals` in all; the total counts both kinds, so
/// `approvals: 2, humans: 1` is met by one operator and one agent.
pub fn approval_shortfall(
    (approvals, humans, agents): (u8, u8, u8),
    have: ApprovalCount,
) -> Option<String> {
    let total = u32::from(approvals).max(u32::from(humans) + u32::from(agents));
    let mut missing = Vec::new();
    if have.humans < u32::from(humans) {
        missing.push(format!("{} human", u32::from(humans) - have.humans));
    }
    if have.agents < u32::from(agents) {
        missing.push(format!("{} agent", u32::from(agents) - have.agents));
    }
    if missing.is_empty() && have.total() < total {
        missing.push(format!("{} more", total - have.total()));
    }
    if missing.is_empty() {
        return None;
    }
    Some(format!(
        "missing {} approval(s) ({} of {total} given)",
        missing.join(" and "),
        have.total()
    ))
}

fn evaluate_rule(guardrail: &Guardrail, facts: &Facts) -> RuleOutcome {
    if !guardrail.moments.contains(&facts.moment) {
        return RuleOutcome {
            name: guardrail.name.clone(),
            evaluated: false,
            applied: false,
            effect: None,
            nodes: Vec::new(),
        };
    }
    let mut nodes = Vec::new();
    let applied = walk(&guardrail.when, "when", facts, &mut nodes);
    RuleOutcome {
        name: guardrail.name.clone(),
        evaluated: true,
        applied,
        effect: applied.then(|| guardrail.then.clone()),
        nodes,
    }
}

fn kind(condition: &Condition) -> &'static str {
    match condition {
        Condition::All { .. } => "all",
        Condition::Any { .. } => "any",
        Condition::Not { .. } => "not",
        Condition::RefMatches { .. } => "ref_matches",
        Condition::PathMatches { .. } => "path_matches",
        Condition::ChangeSizeOver { .. } => "change_size_over",
        Condition::ActorKind { .. } => "actor_kind",
        Condition::CheckStatus { .. } => "check_status",
    }
}

/// Evaluates a node, pushing it before its children, and returns whether it holds.
fn walk(condition: &Condition, path: &str, facts: &Facts, out: &mut Vec<NodeOutcome>) -> bool {
    let slot = out.len();
    out.push(NodeOutcome {
        path: path.to_owned(),
        kind: kind(condition),
        result: NodeResult::Skipped,
    });
    let holds = match condition {
        Condition::All { of } | Condition::Any { of } => {
            let all = matches!(condition, Condition::All { .. });
            let mut settled = false;
            let mut holds = all;
            for (index, child) in of.iter().enumerate() {
                let child_path = format!("{path}.of[{index}]");
                if settled {
                    skip(child, &child_path, out);
                } else if walk(child, &child_path, facts, out) != all {
                    // A false child settles `all`; a true one settles `any`.
                    settled = true;
                    holds = !all;
                }
            }
            holds
        }
        Condition::Not { of } => !walk(of, &format!("{path}.of"), facts, out),
        Condition::RefMatches { pattern } => glob_matches(pattern, &facts.target_ref),
        Condition::PathMatches { pattern } => facts.paths.iter().any(|p| glob_matches(pattern, p)),
        Condition::ChangeSizeOver { files, lines } => {
            files.is_some_and(|n| facts.paths.len() > n as usize)
                || lines.is_some_and(|n| facts.lines_changed > n)
        }
        Condition::ActorKind { is } => facts.actor == *is,
        Condition::CheckStatus { name, is } => {
            facts
                .checks
                .get(name)
                .copied()
                .unwrap_or(CheckStatus::Missing)
                == *is
        }
    };
    out[slot].result = if holds {
        NodeResult::Matched
    } else {
        NodeResult::NotMatched
    };
    holds
}

fn skip(condition: &Condition, path: &str, out: &mut Vec<NodeOutcome>) {
    out.push(NodeOutcome {
        path: path.to_owned(),
        kind: kind(condition),
        result: NodeResult::Skipped,
    });
    match condition {
        Condition::All { of } | Condition::Any { of } => {
            for (index, child) in of.iter().enumerate() {
                skip(child, &format!("{path}.of[{index}]"), out);
            }
        }
        Condition::Not { of } => skip(of, &format!("{path}.of"), out),
        _ => {}
    }
}

/// Whether `text` matches a glob: `*` and `?` stay within a path segment,
/// `**` crosses them.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some((b'*', rest)) => {
                if let Some(rest) = rest.strip_prefix(b"*") {
                    // `**` and an optional slash after it.
                    let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                    (0..=t.len()).any(|i| go(rest, &t[i..]))
                } else {
                    let limit = t.iter().position(|c| *c == b'/').unwrap_or(t.len());
                    (0..=limit).any(|i| go(rest, &t[i..]))
                }
            }
            Some((b'?', rest)) => t.first().is_some_and(|c| *c != b'/') && go(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    go(pattern.as_bytes(), text.as_bytes())
}

/// A finding about a tree's shape, not about any run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LintWarning {
    /// The guardrail.
    pub guardrail: String,
    /// The node.
    pub path: String,
    /// What is wrong.
    pub message: &'static str,
}

/// Structural findings on a set: shapes that never do what they seem to.
pub fn lint(set: &GuardrailSet) -> Vec<LintWarning> {
    let mut warnings = Vec::new();
    for guardrail in &set.guardrails {
        lint_node(&guardrail.name, &guardrail.when, "when", &mut warnings);
    }
    warnings
}

fn lint_node(name: &str, node: &Condition, path: &str, out: &mut Vec<LintWarning>) {
    let mut warn = |path: &str, message| {
        out.push(LintWarning {
            guardrail: name.to_owned(),
            path: path.to_owned(),
            message,
        });
    };
    match node {
        Condition::All { of } | Condition::Any { of } => {
            let all = matches!(node, Condition::All { .. });
            for (index, child) in of.iter().enumerate() {
                if of[..index].contains(child) {
                    warn(&format!("{path}.of[{index}]"), "repeats an earlier sibling");
                }
                if let Condition::Not { of: inner } = child
                    && of.iter().any(|other| other == inner.as_ref())
                {
                    {
                        warn(
                            path,
                            if all {
                                "holds a condition and its negation: never true"
                            } else {
                                "holds a condition and its negation: always true"
                            },
                        );
                    }
                }
            }
            if of.len() == 1 {
                warn(path, "a group of one child is the child");
            }
            drop(warn);
            for (index, child) in of.iter().enumerate() {
                lint_node(name, child, &format!("{path}.of[{index}]"), out);
            }
        }
        Condition::Not { of } => {
            if matches!(of.as_ref(), Condition::Not { .. }) {
                warn(path, "a double negation is the condition itself");
            }
            drop(warn);
            lint_node(name, of, &format!("{path}.of"), out);
        }
        Condition::RefMatches { pattern } | Condition::PathMatches { pattern }
            if pattern == "**" || pattern == "*" =>
        {
            warn(path, "matches everything");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(yaml: &str) -> GuardrailSet {
        GuardrailSet::parse(yaml).unwrap()
    }

    fn facts(moment: Moment, paths: &[&str], actor: GuardrailActor) -> Facts {
        Facts {
            moment,
            target_ref: "refs/heads/main".into(),
            paths: paths.iter().map(|p| (*p).to_owned()).collect(),
            lines_changed: 10,
            actor,
            checks: BTreeMap::new(),
        }
    }

    const INFRA: &str = "
guardrails:
  - name: protect-infra
    moments: [propose]
    when:
      type: all
      of:
        - type: path_matches
          pattern: infra/**
        - type: actor_kind
          is: agent
    then: { type: deny }
";

    #[test]
    fn denies_and_reports_the_matched_nodes() {
        let decision = evaluate(
            &[&set(INFRA)],
            &facts(Moment::Propose, &["infra/a/b.tf"], GuardrailActor::Agent),
        );
        assert_eq!(
            decision.verdict,
            Verdict::Deny(vec!["protect-infra".into()])
        );
        let results: Vec<_> = decision.rules[0]
            .nodes
            .iter()
            .map(|n| (n.path.as_str(), n.result))
            .collect();
        assert_eq!(
            results,
            [
                ("when", NodeResult::Matched),
                ("when.of[0]", NodeResult::Matched),
                ("when.of[1]", NodeResult::Matched)
            ]
        );
    }

    #[test]
    fn a_failed_child_skips_the_rest() {
        let decision = evaluate(
            &[&set(INFRA)],
            &facts(Moment::Propose, &["src/x.rs"], GuardrailActor::Agent),
        );
        assert_eq!(decision.verdict, Verdict::Allow);
        assert_eq!(decision.rules[0].nodes[2].result, NodeResult::Skipped);
    }

    #[test]
    fn other_moments_are_not_evaluated() {
        let decision = evaluate(
            &[&set(INFRA)],
            &facts(Moment::Integrate, &["infra/a"], GuardrailActor::Agent),
        );
        assert!(!decision.rules[0].evaluated);
        assert_eq!(decision.verdict, Verdict::Allow);
    }

    #[test]
    fn deny_beats_require_beats_warn_whatever_the_order() {
        let yaml = |order: &[&str]| {
            let rules: Vec<String> = order
                .iter()
                .map(|effect| {
                    format!(
                        "  - name: r-{effect}\n    moments: [propose]\n    when: {{ type: actor_kind, is: agent }}\n    then: {}\n",
                        match *effect {
                            "deny" => "{ type: deny }",
                            "require" => "{ type: require_approval, approvals: 2 }",
                            _ => "{ type: warn }",
                        }
                    )
                })
                .collect();
            set(&format!("guardrails:\n{}", rules.concat()))
        };
        let facts = facts(Moment::Propose, &["a"], GuardrailActor::Agent);
        for order in [
            ["deny", "require", "warn"],
            ["warn", "require", "deny"],
            ["require", "warn", "deny"],
        ] {
            assert_eq!(
                evaluate(&[&yaml(&order)], &facts).verdict,
                Verdict::Deny(vec!["r-deny".into()])
            );
        }
        assert_eq!(
            evaluate(&[&yaml(&["warn", "require"])], &facts).verdict,
            Verdict::Require {
                approvals: 2,
                humans: 0,
                agents: 0,
                checks: vec![]
            }
        );
    }

    #[test]
    fn globs() {
        assert!(glob_matches("infra/**", "infra/a/b"));
        assert!(glob_matches("*.lock", "Cargo.lock"));
        assert!(!glob_matches("*.lock", "a/Cargo.lock"));
        assert!(glob_matches("**/*.lock", "a/b/Cargo.lock"));
        assert!(glob_matches("refs/heads/release-?", "refs/heads/release-1"));
        assert!(!glob_matches("infra/*", "infra/a/b"));
    }

    #[test]
    fn lints_shapes_that_never_do_what_they_seem() {
        let findings = lint(&set("guardrails:
  - name: odd
    moments: [propose]
    when:
      type: all
      of:
        - { type: path_matches, pattern: '**' }
        - { type: not, of: { type: path_matches, pattern: '**' } }
    then: { type: warn }"));
        let messages: Vec<_> = findings.iter().map(|f| f.message).collect();
        assert!(messages.contains(&"holds a condition and its negation: never true"));
        assert!(messages.contains(&"matches everything"));
    }

    #[test]
    fn requirements_of_humans_and_agents_take_the_most_of_each_kind() {
        let doc = set("guardrails:
  - name: a
    moments: [propose]
    when: { type: actor_kind, is: agent }
    then: { type: require_approval, humans: 1 }
  - name: b
    moments: [propose]
    when: { type: actor_kind, is: agent }
    then: { type: require_approval, agents: 2, approvals: 1 }
");
        let decision = evaluate(
            &[&doc],
            &facts(Moment::Propose, &["a"], GuardrailActor::Agent),
        );
        assert_eq!(
            decision.verdict,
            Verdict::Require {
                approvals: 1,
                humans: 1,
                agents: 2,
                checks: vec![]
            }
        );
    }

    #[test]
    fn shortfall_names_what_is_missing_by_kind() {
        let have = |humans, agents| ApprovalCount { humans, agents };
        assert_eq!(approval_shortfall((0, 1, 1), have(1, 1)), None);
        assert_eq!(approval_shortfall((0, 0, 0), have(0, 0)), None);
        // Two agents do not make up for the human that is missing.
        assert_eq!(
            approval_shortfall((0, 1, 0), have(0, 2)).unwrap(),
            "missing 1 human approval(s) (2 of 1 given)"
        );
        assert!(
            approval_shortfall((0, 1, 2), have(1, 1))
                .unwrap()
                .contains("1 agent")
        );
        // The total counts both kinds.
        assert_eq!(approval_shortfall((2, 1, 0), have(1, 1)), None);
        assert!(
            approval_shortfall((3, 1, 0), have(1, 1))
                .unwrap()
                .contains("1 more")
        );
    }
}
