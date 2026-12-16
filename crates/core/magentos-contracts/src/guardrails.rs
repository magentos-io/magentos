//! Guardrails: rules the control plane enforces on what agents may do.
//!
//! A [`Guardrail`] is a condition tree and an effect: when the tree holds for
//! a [`Moment`] of a task's life, the effect applies. A scope (organisation,
//! project, or repository) keeps a [`GuardrailSet`], a versioned document
//! that is JSON when stored and may be written as YAML. The leaves are a
//! closed list, so no expression a caller writes is ever run.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{TaskId, UserId, ValidationError};

/// The most guardrails a set may hold.
pub const MAX_GUARDRAILS: usize = 50;
/// The deepest a condition tree may nest, the root being 1.
pub const MAX_CONDITION_DEPTH: usize = 5;
/// The most nodes a condition tree may hold.
pub const MAX_CONDITION_NODES: usize = 32;
/// The longest glob, name, or label, in characters.
pub const MAX_PATTERN_LENGTH: usize = 200;

/// When in a task's life a guardrail is evaluated.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Moment {
    /// An agent claims a task.
    Claim,
    /// An agent proposes a change.
    Propose,
    /// A change is about to be integrated.
    Integrate,
}

/// Who acts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum GuardrailActor {
    /// An enrolled agent.
    Agent,
    /// A person.
    User,
    /// An operator.
    Operator,
}

/// What a named check reported.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum CheckStatus {
    /// It passed.
    Passed,
    /// It failed.
    Failed,
    /// It has not reported.
    Missing,
}

/// A node of a condition tree.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Condition {
    /// Holds when every child holds.
    All {
        /// The children, at least one.
        of: Vec<Condition>,
    },
    /// Holds when any child holds.
    Any {
        /// The children, at least one.
        of: Vec<Condition>,
    },
    /// Holds when its child does not.
    Not {
        /// The child.
        of: Box<Condition>,
    },
    /// The target ref matches a glob (`*` within a segment, `**` across).
    RefMatches {
        /// The glob.
        pattern: String,
    },
    /// Any changed path matches a glob.
    PathMatches {
        /// The glob.
        pattern: String,
    },
    /// The change touches more than `files` files or `lines` lines.
    ChangeSizeOver {
        /// The file count above which it holds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<u32>,
        /// The changed-line count above which it holds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
    },
    /// The actor is of this kind.
    ActorKind {
        /// The kind.
        is: GuardrailActor,
    },
    /// A named check has this status.
    CheckStatus {
        /// The check, as named in `.magentos.toml`.
        name: String,
        /// The status.
        is: CheckStatus,
    },
}

/// What happens when a guardrail's condition holds.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Effect {
    /// Refuse.
    Deny,
    /// Hold until enough approvals are in: `approvals` of any kind, and at
    /// least `humans` from operators and `agents` from agent reviewers.
    RequireApproval {
        /// The approvals of any kind, 0 to 10. The change needs the most of
        /// this and of `humans` plus `agents`.
        #[serde(default, skip_serializing_if = "is_zero")]
        approvals: u8,
        /// The approvals that must come from humans, 0 to 10.
        #[serde(default, skip_serializing_if = "is_zero")]
        humans: u8,
        /// The approvals that must come from agent reviewers, 0 to 10.
        #[serde(default, skip_serializing_if = "is_zero")]
        agents: u8,
    },
    /// Hold until a check passes.
    RequireCheck {
        /// The check's name.
        name: String,
    },
    /// Allow, and say so.
    Warn,
}

/// One rule.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Guardrail {
    /// Its name, unique in its set.
    pub name: String,
    /// What it is for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The moments it is evaluated at.
    pub moments: Vec<Moment>,
    /// When it applies.
    pub when: Condition,
    /// What it does.
    pub then: Effect,
}

/// What a guardrail set belongs to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum GuardrailScope {
    /// Every project of an organisation.
    Organization,
    /// One project.
    Project,
    /// One repository.
    Repository,
}

impl GuardrailScope {
    /// Its name in the database and in routes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::Project => "project",
            Self::Repository => "repository",
        }
    }
}

/// A scope's guardrails as the API reports them.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailSetResponse {
    /// What the set belongs to.
    pub scope: GuardrailScope,
    /// The organisation, project, or repository.
    pub scope_id: Uuid,
    /// The version, from 1; 0 for a scope that never set any.
    pub version: i32,
    /// The guardrails.
    pub document: GuardrailSet,
    /// Who defined it, when a user did.
    pub defined_by: Option<UserId>,
    /// When; absent for a scope that never set any.
    pub defined_at: Option<DateTime<Utc>>,
}

/// Asks whether a document is valid, and what its shape says.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ValidateGuardrailsRequest {
    /// The document, as JSON or YAML.
    pub document: String,
}

/// A finding about the shape of a tree.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailWarning {
    /// The guardrail.
    pub guardrail: String,
    /// The node, as `when.of[1]`.
    pub path: String,
    /// What is wrong.
    pub message: String,
}

/// The answer to a validation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ValidateGuardrailsResponse {
    /// Whether the document parses and holds every rule.
    pub valid: bool,
    /// Why not, when it is not valid.
    pub error: Option<String>,
    /// The document as JSON, when valid.
    pub document: Option<GuardrailSet>,
    /// Shapes that never do what they seem to, when valid.
    pub warnings: Vec<GuardrailWarning>,
}

/// A change to judge, and the scope whose guardrails judge it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SimulateGuardrailsRequest {
    /// The scope.
    pub scope: GuardrailScope,
    /// Its organisation, project, or repository.
    pub scope_id: Uuid,
    /// A draft that stands in for the scope's own guardrails; the stored
    /// ones (and those it inherits) apply when absent.
    #[serde(default)]
    pub draft: Option<GuardrailSet>,
    /// The moment.
    pub moment: Moment,
    /// The ref the change targets.
    pub target_ref: String,
    /// The paths it touches.
    #[serde(default)]
    pub paths: Vec<String>,
    /// The lines it adds and removes.
    #[serde(default)]
    pub lines_changed: u32,
    /// Who acts.
    pub actor: GuardrailActor,
    /// What checks reported.
    #[serde(default)]
    pub checks: BTreeMap<String, CheckStatus>,
}

/// What one node of a tree found.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum NodeVerdict {
    /// The condition held.
    Matched,
    /// It did not.
    NotMatched,
    /// An earlier sibling settled the group.
    Skipped,
}

/// A node's result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailNodeResult {
    /// Where the node is, as `when.of[1]`.
    pub path: String,
    /// Its kind.
    pub kind: String,
    /// What it found.
    pub result: NodeVerdict,
}

/// What one guardrail did.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailRuleResult {
    /// Its name.
    pub name: String,
    /// Whether it applies at the moment.
    pub evaluated: bool,
    /// Whether its condition held.
    pub applied: bool,
    /// Every node.
    pub nodes: Vec<GuardrailNodeResult>,
}

/// The verdict.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum GuardrailVerdict {
    /// Nothing applies.
    Allow,
    /// Allowed, with these guardrails to mention.
    Warn {
        /// Their names.
        guardrails: Vec<String>,
    },
    /// Held until the approvals and checks are met.
    Require {
        /// The most approvals of any kind any guardrail asks for.
        approvals: u8,
        /// The most human approvals any guardrail asks for.
        #[serde(default)]
        humans: u8,
        /// The most agent approvals any guardrail asks for.
        #[serde(default)]
        agents: u8,
        /// The checks that must pass.
        checks: Vec<String>,
    },
    /// Refused.
    Deny {
        /// The guardrails that refuse.
        guardrails: Vec<String>,
    },
}

/// A decision and how it came about.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailDecisionResponse {
    /// The verdict.
    pub verdict: GuardrailVerdict,
    /// Each guardrail, in order.
    pub rules: Vec<GuardrailRuleResult>,
}

/// Event queued each time guardrails judged a task at a moment, whatever the
/// verdict. Analytics reads the per-node results from it.
pub const GUARDRAIL_EVALUATED: &str = "io.magentos.guardrail.evaluated.v1";

/// The version of a scope's guardrails that took part in a decision.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailVersion {
    /// The scope.
    pub scope: GuardrailScope,
    /// Its organisation, project, or repository.
    pub scope_id: Uuid,
    /// The version.
    pub version: i32,
}

/// Payload of [`GUARDRAIL_EVALUATED`]. It holds identifiers and results only:
/// never a changed path or a file's content.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailEvaluated {
    /// The task.
    pub task_id: TaskId,
    /// The moment.
    pub moment: Moment,
    /// The guardrails in force, one version per scope.
    pub versions: Vec<GuardrailVersion>,
    /// The decision and every node's result.
    pub decision: GuardrailDecisionResponse,
}

/// The guardrails of one scope.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GuardrailSet {
    /// The rules.
    #[serde(default)]
    pub guardrails: Vec<Guardrail>,
}

impl Condition {
    /// How many nodes the tree holds.
    pub fn node_count(&self) -> usize {
        match self {
            Self::All { of } | Self::Any { of } => {
                1 + of.iter().map(Self::node_count).sum::<usize>()
            }
            Self::Not { of } => 1 + of.node_count(),
            _ => 1,
        }
    }

    /// How deep the tree nests, a leaf being 1.
    pub fn depth(&self) -> usize {
        match self {
            Self::All { of } | Self::Any { of } => {
                1 + of.iter().map(Self::depth).max().unwrap_or(0)
            }
            Self::Not { of } => 1 + of.depth(),
            _ => 1,
        }
    }

    /// Whether a leaf needs facts that exist only at some moments, and
    /// whether `moment` has them.
    pub fn available_at(&self, moment: Moment) -> bool {
        match self {
            Self::All { of } | Self::Any { of } => of.iter().all(|c| c.available_at(moment)),
            Self::Not { of } => of.available_at(moment),
            Self::PathMatches { .. } | Self::ChangeSizeOver { .. } => moment != Moment::Claim,
            Self::CheckStatus { .. } => moment == Moment::Integrate,
            Self::RefMatches { .. } | Self::ActorKind { .. } => true,
        }
    }

    fn validate(&self, path: &str) -> Result<(), ValidationError> {
        let fail = |message: &str| {
            Err(ValidationError::InvalidGuardrail(format!(
                "{path}: {message}"
            )))
        };
        match self {
            Self::All { of } | Self::Any { of } => {
                if of.is_empty() {
                    return fail("a group needs at least one child");
                }
                for (index, child) in of.iter().enumerate() {
                    child.validate(&format!("{path}.of[{index}]"))?;
                }
            }
            Self::Not { of } => of.validate(&format!("{path}.of"))?,
            Self::RefMatches { pattern } | Self::PathMatches { pattern } => {
                validate_text(pattern).or_else(fail)?;
            }
            Self::ChangeSizeOver { files, lines } => {
                if files.is_none() && lines.is_none() {
                    return fail("set files, lines, or both");
                }
            }
            Self::ActorKind { .. } => {}
            Self::CheckStatus { name, .. } => validate_text(name).or_else(fail)?,
        }
        Ok(())
    }
}

fn validate_text(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        return Err("must not be blank");
    }
    if text.chars().count() > MAX_PATTERN_LENGTH || text.chars().any(char::is_control) {
        return Err("must be at most 200 printable characters");
    }
    Ok(())
}

impl Guardrail {
    /// Verifies one rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let at = |message: String| {
            ValidationError::InvalidGuardrail(format!("{}: {message}", self.name))
        };
        validate_text(&self.name).map_err(|m| at(format!("name {m}")))?;
        if self.moments.is_empty() {
            return Err(at("moments must name at least one".into()));
        }
        let depth = self.when.depth();
        if depth > MAX_CONDITION_DEPTH {
            return Err(at(format!(
                "when nests {depth} deep, at most {MAX_CONDITION_DEPTH}"
            )));
        }
        let nodes = self.when.node_count();
        if nodes > MAX_CONDITION_NODES {
            return Err(at(format!(
                "when holds {nodes} nodes, at most {MAX_CONDITION_NODES}"
            )));
        }
        self.when.validate("when")?;
        for moment in &self.moments {
            if !self.when.available_at(*moment) {
                return Err(at(format!(
                    "when uses a fact that does not exist at {moment:?}; see docs/GUARDRAILS.md"
                )));
            }
        }
        match &self.then {
            Effect::RequireApproval {
                approvals,
                humans,
                agents,
            } => {
                if [approvals, humans, agents].iter().any(|n| **n > 10) {
                    Err(at("approvals, humans, and agents are at most 10".into()))
                } else if approvals.max(&humans.saturating_add(*agents)) == &0 {
                    Err(at(
                        "require_approval needs approvals, humans, or agents above 0".into(),
                    ))
                } else {
                    Ok(())
                }
            }
            Effect::RequireCheck { name } => {
                validate_text(name).map_err(|m| at(format!("check name {m}")))
            }
            _ => Ok(()),
        }
    }
}

impl GuardrailSet {
    /// Verifies the set.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.guardrails.len() > MAX_GUARDRAILS {
            return Err(ValidationError::InvalidGuardrail(format!(
                "a set holds at most {MAX_GUARDRAILS} guardrails"
            )));
        }
        for (index, guardrail) in self.guardrails.iter().enumerate() {
            guardrail.validate()?;
            if self.guardrails[..index]
                .iter()
                .any(|other| other.name == guardrail.name)
            {
                return Err(ValidationError::InvalidGuardrail(format!(
                    "{}: the name is used twice",
                    guardrail.name
                )));
            }
        }
        Ok(())
    }

    /// Reads a set from JSON or YAML (JSON is YAML, so one parser reads both)
    /// and verifies it.
    pub fn parse(text: &str) -> Result<Self, ValidationError> {
        let set: Self = serde_yaml_ng::from_str(text)
            .map_err(|error| ValidationError::InvalidGuardrail(format!("document: {error}")))?;
        set.validate()?;
        Ok(set)
    }
}

/// Whether a count is zero, so serialization omits it.
fn is_zero(count: &u8) -> bool {
    *count == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = "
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
    fn parses_yaml_and_json_to_the_same_set() {
        let from_yaml = GuardrailSet::parse(YAML).unwrap();
        let json = serde_json::to_string(&from_yaml).unwrap();
        assert_eq!(GuardrailSet::parse(&json).unwrap(), from_yaml);
    }

    #[test]
    fn refuses_unknown_keys_and_empty_groups() {
        assert!(GuardrailSet::parse("guardrails: []\nextra: 1").is_err());
        let empty = YAML.replace(
            "of:\n        - type: path_matches\n          pattern: infra/**\n        - type: actor_kind\n          is: agent",
            "of: []",
        );
        assert!(GuardrailSet::parse(&empty).is_err());
    }

    #[test]
    fn refuses_facts_that_do_not_exist_at_a_moment() {
        let claim = YAML.replace("[propose]", "[claim]");
        let error = GuardrailSet::parse(&claim).unwrap_err().to_string();
        assert!(error.contains("does not exist at Claim"), "{error}");
    }

    #[test]
    fn bounds_depth_and_names() {
        let mut node = Condition::ActorKind {
            is: GuardrailActor::Agent,
        };
        for _ in 0..MAX_CONDITION_DEPTH {
            node = Condition::Not { of: Box::new(node) };
        }
        let rule = Guardrail {
            name: "deep".into(),
            description: String::new(),
            moments: vec![Moment::Propose],
            when: node,
            then: Effect::Warn,
        };
        assert!(rule.validate().is_err());
        let set = GuardrailSet {
            guardrails: vec![
                Guardrail {
                    when: Condition::ActorKind {
                        is: GuardrailActor::Agent,
                    },
                    ..rule.clone()
                },
                Guardrail {
                    when: Condition::ActorKind {
                        is: GuardrailActor::Agent,
                    },
                    ..rule
                },
            ],
        };
        assert!(
            set.validate()
                .unwrap_err()
                .to_string()
                .contains("used twice")
        );
    }

    #[test]
    fn approval_requirements_name_humans_and_agents() {
        let with = |then: &str| GuardrailSet::parse(&YAML.replace("{ type: deny }", then));
        // The older form, a total, still reads and writes back unchanged.
        let total = with("{ type: require_approval, approvals: 2 }").unwrap();
        let json = serde_json::to_string(&total).unwrap();
        assert!(
            json.contains(r#""approvals":2"#) && !json.contains("humans"),
            "{json}"
        );
        let split = with("{ type: require_approval, humans: 1, agents: 2 }").unwrap();
        assert_eq!(
            GuardrailSet::parse(&serde_json::to_string(&split).unwrap()).unwrap(),
            split
        );
        assert!(with("{ type: require_approval }").is_err());
        assert!(with("{ type: require_approval, approvals: 0 }").is_err());
        assert!(with("{ type: require_approval, humans: 11 }").is_err());
    }
}
