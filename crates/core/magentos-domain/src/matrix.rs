//! The duty matrix: what each duty may do and claim, as a versioned document
//! (see `magentos_contracts::versioning`) that every scope edits at runtime.
//!
//! The built-in matrix is where a deployment starts. The deployment's own
//! document replaces it, and each scope below only narrows what the scopes
//! above allow: a duty's task kinds and capabilities can lose entries and a
//! scope may define new duties, but no scope gives a duty something an outer
//! scope took away. Whatever a document says, a **hard floor** holds: a duty
//! may only name capabilities that agents can be granted at all, and a duty
//! that reads and proposes, rather than changes the repository, never claims
//! `work`.

use std::collections::{BTreeMap, BTreeSet};

use magentos_contracts::{
    DUTY_ARCHITECT, DUTY_COMPOSER, DUTY_DEVELOPER, DUTY_ORCHESTRATOR, DUTY_PLANNER, DUTY_REVIEWER,
    DUTY_TESTER, TaskKind, capability, validate_duty,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    access::Registry,
    versioning::{Layer, Rules},
};

/// The capability that lets an agent split a task into subtasks.
pub const TASK_SPLIT: &str = "io.magentos.task.split";
/// The capability that lets an agent advance a flow.
pub const FLOW_ADVANCE: &str = "io.magentos.flow.advance";

/// One duty's entry.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DutyEntry {
    /// What the duty is for, shown in the console.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The kinds of task it may claim, by name.
    #[serde(default)]
    pub kinds: BTreeSet<String>,
    /// The capabilities it holds, beyond what every agent has.
    #[serde(default)]
    pub capabilities: BTreeSet<String>,
}

/// The duty matrix document.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Matrix {
    /// Each duty by name.
    #[serde(default)]
    pub duties: BTreeMap<String, DutyEntry>,
}

fn entry(description: &str, kinds: &[TaskKind], capabilities: &[&str]) -> DutyEntry {
    DutyEntry {
        description: description.to_owned(),
        kinds: kinds.iter().map(|kind| kind.as_str().to_owned()).collect(),
        capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
    }
}

/// The matrix a deployment starts with.
pub fn built_in() -> Matrix {
    let mut duties = BTreeMap::new();
    duties.insert(
        DUTY_ORCHESTRATOR.to_owned(),
        entry(
            "Drives a flow and gathers its results",
            &[TaskKind::Orchestrate],
            &[TASK_SPLIT, FLOW_ADVANCE],
        ),
    );
    duties.insert(
        DUTY_ARCHITECT.to_owned(),
        entry(
            "Proposes design options and asks where several are viable",
            &[TaskKind::Design],
            &[TASK_SPLIT],
        ),
    );
    duties.insert(
        DUTY_PLANNER.to_owned(),
        entry(
            "Sizes and orders a goal into subtasks",
            &[TaskKind::Plan],
            &[TASK_SPLIT],
        ),
    );
    duties.insert(
        DUTY_COMPOSER.to_owned(),
        entry(
            "Structures a goal into a feature brief",
            &[TaskKind::Design],
            &[],
        ),
    );
    duties.insert(
        DUTY_DEVELOPER.to_owned(),
        entry("Changes the repository", &[TaskKind::Work], &[]),
    );
    duties.insert(
        DUTY_TESTER.to_owned(),
        entry("Runs a change's checks and reports", &[TaskKind::Test], &[]),
    );
    duties.insert(
        DUTY_REVIEWER.to_owned(),
        entry(
            "Reads a change and approves or rejects it",
            &[TaskKind::Review],
            &[],
        ),
    );
    Matrix { duties }
}

impl Matrix {
    /// Reads a stored document, or `None` when it does not hold.
    pub fn from_document(document: &Value) -> Option<Self> {
        serde_json::from_value(document.clone()).ok()
    }

    /// The matrix as a document.
    pub fn to_document(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The kinds `duty` may claim; none for a duty the matrix does not know,
    /// so an unknown duty claims nothing.
    pub fn kinds(&self, duty: &str) -> BTreeSet<TaskKind> {
        self.duties
            .get(duty)
            .map(|entry| {
                entry
                    .kinds
                    .iter()
                    .filter_map(|kind| TaskKind::parse(kind))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The capabilities `duty` holds.
    pub fn capabilities(&self, duty: &str) -> BTreeSet<String> {
        self.duties
            .get(duty)
            .map(|entry| entry.capabilities.clone())
            .unwrap_or_default()
    }

    /// Folds the approved layers of the scopes above and at the target, widest
    /// first, into what applies. The deployment's layer replaces the built-in
    /// matrix, entry by entry; each layer below can only take away, so an
    /// entry it shares with the result is intersected, and a duty only it
    /// defines is added. A layer that no longer holds is skipped, which can
    /// only narrow.
    pub fn effective(layers: &[Layer]) -> Self {
        let mut result = built_in();
        for layer in layers {
            let Some(matrix) = Self::from_document(&layer.document) else {
                continue;
            };
            let deployment = layer.scope == magentos_contracts::Scope::Tenant;
            for (duty, entry) in matrix.duties {
                match result.duties.get_mut(&duty) {
                    Some(current) if !deployment => {
                        current.kinds = current.kinds.intersection(&entry.kinds).cloned().collect();
                        current.capabilities = current
                            .capabilities
                            .intersection(&entry.capabilities)
                            .cloned()
                            .collect();
                    }
                    _ => {
                        result.duties.insert(duty, entry);
                    }
                }
            }
        }
        result
    }
}

/// The kinds an agent may claim: its duty's, plus the ones its role tags opt
/// it into (`test` and `review` tasks also need the matching tag), plus
/// discussions, which a person assigns to an agent by name.
pub fn claimable_kinds(
    matrix: &Matrix,
    duty: &str,
    offers_test: bool,
    offers_review: bool,
) -> BTreeSet<TaskKind> {
    let mut kinds = matrix.kinds(duty);
    kinds.insert(TaskKind::Discussion);
    if offers_test {
        kinds.insert(TaskKind::Test);
    }
    if offers_review {
        kinds.insert(TaskKind::Review);
    }
    kinds
}

/// The rules of a duty matrix document.
pub struct MatrixRules;

impl Rules for MatrixRules {
    fn validate(&self, document: &Value) -> Result<(), String> {
        let matrix: Matrix =
            serde_json::from_value(document.clone()).map_err(|error| error.to_string())?;
        let registry = Registry::built_in();
        for (duty, entry) in &matrix.duties {
            validate_duty(duty).map_err(|error| error.to_string())?;
            if entry.description.chars().count() > 200 {
                return Err(format!(
                    "the description of `{duty}` has at most 200 characters"
                ));
            }
            for kind in &entry.kinds {
                let Some(parsed) = TaskKind::parse(kind) else {
                    return Err(format!("`{duty}` names the unknown task kind `{kind}`"));
                };
                // The hard floor: a duty of the reading kinds never changes
                // the repository, whatever a scope writes.
                if parsed == TaskKind::Work
                    && matches!(
                        duty.as_str(),
                        DUTY_ORCHESTRATOR | DUTY_ARCHITECT | DUTY_PLANNER | DUTY_COMPOSER
                    )
                {
                    return Err(format!(
                        "`{duty}` is read-only and cannot claim `work` tasks"
                    ));
                }
            }
            for name in &entry.capabilities {
                let Some(descriptor) = registry.get(name) else {
                    // The capabilities of this matrix are the ones the flow
                    // and the split add, and the registry's.
                    if matches!(name.as_str(), TASK_SPLIT | FLOW_ADVANCE) {
                        continue;
                    }
                    return Err(format!("`{duty}` names the unknown capability `{name}`"));
                };
                if !descriptor.agent_grantable || name == capability::DOCUMENT_MANAGE {
                    return Err(format!(
                        "`{name}` is above what agents can hold and cannot go to `{duty}`"
                    ));
                }
            }
        }
        Ok(())
    }

    fn narrows(&self, outer: &Value, inner: &Value) -> Result<(), String> {
        let (Some(outer), Some(inner)) =
            (Matrix::from_document(outer), Matrix::from_document(inner))
        else {
            return Err("the matrix does not hold".to_owned());
        };
        let outer = Matrix::effective(&[Layer {
            scope: magentos_contracts::Scope::Tenant,
            document: outer.to_document(),
            enforced: false,
        }]);
        for (duty, entry) in &inner.duties {
            let Some(allowed) = outer.duties.get(duty) else {
                continue;
            };
            if let Some(extra) = entry.kinds.difference(&allowed.kinds).next() {
                return Err(format!(
                    "`{duty}` would claim `{extra}`, which the scopes above refuse"
                ));
            }
            if let Some(extra) = entry.capabilities.difference(&allowed.capabilities).next() {
                return Err(format!(
                    "`{duty}` would hold `{extra}`, which the scopes above refuse"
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

    fn layer(scope: &str, document: Value) -> Layer {
        Layer {
            scope: magentos_contracts::Scope::parse(scope).unwrap(),
            document,
            enforced: false,
        }
    }

    #[test]
    fn the_built_in_matrix_validates_and_gives_each_duty_its_kind() {
        let matrix = built_in();
        assert!(MatrixRules.validate(&matrix.to_document()).is_ok());
        assert!(matrix.kinds("developer").contains(&TaskKind::Work));
        assert!(matrix.kinds("planner").contains(&TaskKind::Plan));
        assert!(!matrix.kinds("planner").contains(&TaskKind::Work));
        assert!(matrix.capabilities("planner").contains(TASK_SPLIT));
        assert!(!matrix.capabilities("developer").contains(TASK_SPLIT));
        assert!(matrix.kinds("no-such-duty").is_empty());
    }

    #[test]
    fn a_read_only_duty_cannot_be_given_work() {
        let doc = json!({"duties": {"planner": {"kinds": ["work"]}}});
        assert!(MatrixRules.validate(&doc).is_err());
        let doc = json!({"duties": {"custom": {"kinds": ["work", "review"]}}});
        assert!(MatrixRules.validate(&doc).is_ok());
    }

    #[test]
    fn capabilities_above_the_agent_ceiling_are_refused() {
        let doc = json!({"duties": {"custom": {"capabilities": ["io.magentos.kit.manage"]}}});
        assert!(MatrixRules.validate(&doc).is_err());
        let doc = json!({"duties": {"custom": {"capabilities": ["io.magentos.document.manage"]}}});
        assert!(MatrixRules.validate(&doc).is_err());
        let doc = json!({"duties": {"custom": {"capabilities": ["io.magentos.nope"]}}});
        assert!(MatrixRules.validate(&doc).is_err());
        let doc = json!({"duties": {"custom": {"capabilities": ["io.magentos.task.split"]}}});
        assert!(MatrixRules.validate(&doc).is_ok());
    }

    #[test]
    fn a_scope_below_can_only_take_away() {
        let outer = built_in().to_document();
        let narrower = json!({"duties": {"planner": {"kinds": ["plan"], "capabilities": []}}});
        assert!(MatrixRules.narrows(&outer, &narrower).is_ok());
        let wider = json!({"duties": {"planner": {"kinds": ["plan", "design"]}}});
        assert!(MatrixRules.narrows(&outer, &wider).is_err());
    }

    #[test]
    fn effective_folds_layers_so_inner_scopes_only_narrow() {
        let org = json!({"duties": {"planner": {"kinds": ["plan"], "capabilities": []}}});
        let project = json!({"duties": {"planner": {"kinds": ["plan", "design"]}}});
        let layers = [layer("organization", org), layer("project", project)];
        let matrix = Matrix::effective(&layers);
        assert_eq!(
            matrix.kinds("planner"),
            BTreeSet::from([TaskKind::Plan]),
            "the project cannot widen what the organization took away"
        );
        assert!(matrix.capabilities("planner").is_empty());
        let deployment = json!({"duties": {"developer": {"kinds": ["work", "test"]}}});
        let matrix = Matrix::effective(&[layer("deployment", deployment)]);
        assert!(matrix.kinds("developer").contains(&TaskKind::Test));
    }

    #[test]
    fn role_tags_and_discussions_add_to_a_duty_not_replace_it() {
        let kinds = claimable_kinds(&built_in(), "developer", true, false);
        assert!(kinds.contains(&TaskKind::Work));
        assert!(kinds.contains(&TaskKind::Test));
        assert!(!kinds.contains(&TaskKind::Review));
        assert!(kinds.contains(&TaskKind::Discussion));
        assert!(!claimable_kinds(&built_in(), "planner", false, false).contains(&TaskKind::Work));
    }
}
