//! Blueprints: the catalog of documents a deployment starts from. A blueprint
//! is a document of some kind (a flow, a duty matrix, a limits preset) with a
//! name and a description. Installing one is saving its document at a scope,
//! as a draft a person approves; the catalog itself never changes, so a
//! blueprint can be compared with what was installed and upgraded on purpose.

use magentos_contracts::{BlueprintResponse, DEFAULT_DOCUMENT_NAME, DocumentKind};
use serde_json::Value;

use crate::{flow, limits::Limits, loop_def, matrix};

/// The built-in blueprints, flows first.
pub fn catalog() -> Vec<BlueprintResponse> {
    let mut blueprints: Vec<BlueprintResponse> = flow::built_in()
        .into_iter()
        .map(|(name, description, flow)| BlueprintResponse {
            name: name.to_owned(),
            kind: DocumentKind::Flow,
            install_as: name.to_owned(),
            description: description.to_owned(),
            document: flow.to_document(),
        })
        .collect();
    blueprints.extend(
        loop_def::built_in()
            .into_iter()
            .map(|(name, description, def)| BlueprintResponse {
                name: name.to_owned(),
                kind: DocumentKind::Loop,
                install_as: name.to_owned(),
                description: description.to_owned(),
                document: def.to_document(),
            }),
    );
    blueprints.push(BlueprintResponse {
        name: "default-duties".to_owned(),
        kind: DocumentKind::DutyMatrix,
        install_as: DEFAULT_DOCUMENT_NAME.to_owned(),
        description:
            "The built-in duty matrix: seven duties, each with its task kinds and capabilities."
                .to_owned(),
        document: matrix::built_in().to_document(),
    });
    for (name, description, document) in limit_presets() {
        blueprints.push(BlueprintResponse {
            name: name.to_owned(),
            kind: DocumentKind::Limits,
            install_as: DEFAULT_DOCUMENT_NAME.to_owned(),
            description: description.to_owned(),
            document,
        });
    }
    blueprints
}

fn limit_presets() -> Vec<(&'static str, &'static str, Value)> {
    let strict = {
        let mut limits = Limits::default();
        limits.subtasks.max_children = 4;
        limits.subtasks.max_tree = 12;
        limits.subtasks.max_splits_per_agent_hour = 2;
        limits.detection.max_files = 25;
        limits.detection.max_lines = 800;
        for level in limits.autonomy.classes.values_mut() {
            if *level == crate::limits::Autonomy::RecommendProceed {
                *level = crate::limits::Autonomy::Ask;
            }
        }
        limits.autonomy.min_confidence = 0.85;
        limits.autonomy.max_options_before_asking = 2;
        limits.to_document()
    };
    let balanced = {
        let mut limits = Limits::default();
        limits.subtasks.mode = crate::limits::SubtaskMode::Propose;
        limits.assist.enabled = true;
        limits.to_document()
    };
    let autonomous = {
        let mut limits = Limits::default();
        limits.subtasks.mode = crate::limits::SubtaskMode::Direct;
        limits.assist.enabled = true;
        limits.assist.require_review = true;
        limits.autonomy.classes.insert(
            "dependency".to_owned(),
            crate::limits::Autonomy::RecommendProceed,
        );
        limits.autonomy.min_confidence = 0.6;
        limits.autonomy.max_options_before_asking = 4;
        limits.to_document()
    };
    vec![
        (
            "strict",
            "Splitting off; small caps; asks a person for anything that is not naming or layout.",
            strict,
        ),
        (
            "balanced",
            "Agents propose splits and a person accepts; assisted features on; the default autonomy.",
            balanced,
        ),
        (
            "autonomous",
            "Planners create subtasks themselves and recommended choices proceed, within the same hard floor: security and irreversible steps always ask.",
            autonomous,
        ),
    ]
}

/// The built-in blueprint called `name` of `kind`, if there is one.
pub fn find(kind: DocumentKind, name: &str) -> Option<BlueprintResponse> {
    catalog()
        .into_iter()
        .find(|blueprint| blueprint.kind == kind && blueprint.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::versioning::rules;

    #[test]
    fn every_blueprint_validates_under_its_kinds_rules() {
        for blueprint in catalog() {
            assert!(
                rules(blueprint.kind).validate(&blueprint.document).is_ok(),
                "{} ({})",
                blueprint.name,
                blueprint.kind.as_str()
            );
        }
    }

    #[test]
    fn names_are_unique_per_kind() {
        let blueprints = catalog();
        for (index, one) in blueprints.iter().enumerate() {
            assert!(
                !blueprints[index + 1..]
                    .iter()
                    .any(|other| other.kind == one.kind && other.name == one.name),
                "{}",
                one.name
            );
        }
    }

    #[test]
    fn the_catalog_has_the_four_flows_the_duty_set_and_three_presets() {
        let blueprints = catalog();
        assert_eq!(
            blueprints
                .iter()
                .filter(|b| b.kind == DocumentKind::Flow)
                .count(),
            4
        );
        assert!(find(DocumentKind::DutyMatrix, "default-duties").is_some());
        assert!(find(DocumentKind::Limits, "autonomous").is_some());
        assert!(find(DocumentKind::Limits, "nope").is_none());
    }
}
