//! Versioned documents, as pure rules: what makes two documents equal, what
//! differs between two revisions, how a scope may narrow the scopes above it,
//! and what each kind must hold.
//!
//! Storage keeps the revisions (`magentos_storage::versioned`); nothing here
//! does I/O. Each kind implements [`Rules`] once, and every other part of the
//! mechanism (saving, history, rollback, approval, proposals, the console's
//! history panel) works for it without more code.

use magentos_contracts::{DocumentKind, RevisionChange};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// What one kind of document must hold, and how its scopes add up.
pub trait Rules: Sync {
    /// Verifies a document of this kind, as stored and as read back. A stored
    /// document that no longer passes is treated as absent by consumers
    /// (they fail closed), so an old row can never widen anything.
    fn validate(&self, document: &Value) -> Result<(), String>;

    /// Verifies that `inner`, saved at a narrower scope, only narrows `outer`,
    /// the effective document of the scopes above. Kinds whose scopes do not
    /// narrow accept any `inner`.
    fn narrows(&self, outer: &Value, inner: &Value) -> Result<(), String> {
        let _ = (outer, inner);
        Ok(())
    }
}

/// Rules of a kind with no constraint beyond being an object.
struct Open;

impl Rules for Open {
    fn validate(&self, document: &Value) -> Result<(), String> {
        if document.is_object() {
            Ok(())
        } else {
            Err("a document is a JSON object".to_owned())
        }
    }
}

/// The rules of `kind`. Kinds register their own as they are built; a kind
/// without any yet holds any object.
pub fn rules(kind: DocumentKind) -> &'static dyn Rules {
    match kind {
        DocumentKind::DutyMatrix => &crate::matrix::MatrixRules,
        DocumentKind::Limits => &crate::limits::LimitsRules,
        DocumentKind::Flow => &crate::flow::FlowRules,
        DocumentKind::Loop => &crate::loop_def::LoopRules,
        DocumentKind::FeatureBrief => &crate::brief::BriefRules,
        DocumentKind::Blueprint => &Open,
        DocumentKind::Preferences => &crate::preferences::PreferencesRules,
    }
}

/// The JSON of `value` with every object's keys in order and no whitespace,
/// so equal documents give equal bytes.
pub fn canonical_json(value: &Value) -> String {
    fn write(value: &Value, out: &mut String) {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push('{');
                for (index, key) in keys.into_iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String(key.clone()).to_string());
                    out.push(':');
                    write(&map[key], out);
                }
                out.push('}');
            }
            Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write(item, out);
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(value, &mut out);
    out
}

/// The hash of a document's canonical JSON, in hex.
pub fn content_hash(value: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical_json(value).as_bytes()))
}

/// What differs between two documents, as JSON-pointer paths in order.
/// Arrays compare by position; an object key or an array item that exists on
/// one side only is an addition or a removal.
pub fn diff(before: &Value, after: &Value) -> Vec<RevisionChange> {
    let mut changes = Vec::new();
    walk("", before, after, &mut changes);
    changes
}

fn pointer_escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn walk(path: &str, before: &Value, after: &Value, changes: &mut Vec<RevisionChange>) {
    match (before, after) {
        (Value::Object(left), Value::Object(right)) => {
            let mut keys: Vec<&String> = left.keys().chain(right.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let child = format!("{path}/{}", pointer_escape(key));
                match (left.get(key), right.get(key)) {
                    (Some(l), Some(r)) => walk(&child, l, r, changes),
                    (Some(l), None) => changes.push(RevisionChange {
                        path: child,
                        before: Some(l.clone()),
                        after: None,
                    }),
                    (None, Some(r)) => changes.push(RevisionChange {
                        path: child,
                        before: None,
                        after: Some(r.clone()),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            for index in 0..left.len().max(right.len()) {
                let child = format!("{path}/{index}");
                match (left.get(index), right.get(index)) {
                    (Some(l), Some(r)) => walk(&child, l, r, changes),
                    (Some(l), None) => changes.push(RevisionChange {
                        path: child,
                        before: Some(l.clone()),
                        after: None,
                    }),
                    (None, Some(r)) => changes.push(RevisionChange {
                        path: child,
                        before: None,
                        after: Some(r.clone()),
                    }),
                    (None, None) => {}
                }
            }
        }
        (l, r) if l == r => {}
        (l, r) => changes.push(RevisionChange {
            path: path.to_owned(),
            before: Some(l.clone()),
            after: Some(r.clone()),
        }),
    }
}

/// A scope's layer of one kind, widest scope first.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// The scope the layer belongs to.
    pub scope: magentos_contracts::Scope,
    /// The document the scope holds.
    pub document: Value,
    /// Whether the scopes below may not change it.
    pub enforced: bool,
}

/// Why a scope may not save a document.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Refusal {
    /// The document fails its kind's rules.
    #[error("{0}")]
    Invalid(String),
    /// A scope above locked the document.
    #[error("the {scope} scope enforces this document; narrower scopes cannot change it")]
    Enforced {
        /// The scope that locked it.
        scope: String,
    },
    /// The document widens what the scopes above allow.
    #[error("it would widen what the scopes above allow: {0}")]
    Widens(String),
    /// Only kinds that scopes can lock may be locked.
    #[error("a {0} cannot be enforced")]
    CannotEnforce(&'static str),
}

/// Verifies a save of `document` at a scope below `layers`: the document
/// holds, no scope above locked it, and it only narrows the nearest layer
/// above (each layer was itself checked against the ones above it).
pub fn check_save(
    kind: DocumentKind,
    layers: &[Layer],
    document: &Value,
    enforce: bool,
) -> Result<(), Refusal> {
    let rules = rules(kind);
    rules.validate(document).map_err(Refusal::Invalid)?;
    if enforce && !kind.can_be_enforced() {
        return Err(Refusal::CannotEnforce(kind.as_str()));
    }
    if let Some(locked) = layers.iter().find(|layer| layer.enforced) {
        return Err(Refusal::Enforced {
            scope: locked.scope.to_string(),
        });
    }
    if let Some(outer) = layers.last() {
        rules
            .narrows(&outer.document, document)
            .map_err(Refusal::Widens)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn equal_documents_hash_equal_whatever_their_key_order() {
        let a = json!({"b": 1, "a": {"y": [1, 2], "x": null}});
        let b = json!({"a": {"x": null, "y": [1, 2]}, "b": 1});
        assert_eq!(content_hash(&a), content_hash(&b));
        assert_ne!(content_hash(&a), content_hash(&json!({"b": 2})));
    }

    #[test]
    fn a_diff_names_each_change_by_path() {
        let before = json!({"a": 1, "steps": [{"role": "x"}], "gone": true});
        let after = json!({"a": 2, "steps": [{"role": "x"}, {"role": "y"}], "new": "n"});
        let paths: Vec<_> = diff(&before, &after)
            .into_iter()
            .map(|change| change.path)
            .collect();
        assert_eq!(paths, ["/a", "/gone", "/new", "/steps/1"]);
        assert!(diff(&before, &before).is_empty());
    }

    #[test]
    fn a_locked_scope_blocks_the_ones_below() {
        let layers = [Layer {
            scope: magentos_contracts::Scope::Organization,
            document: json!({}),
            enforced: true,
        }];
        let err = check_save(DocumentKind::Limits, &layers, &json!({}), false).unwrap_err();
        assert!(matches!(err, Refusal::Enforced { .. }));
        assert!(check_save(DocumentKind::Limits, &[], &json!({}), false).is_ok());
    }

    #[test]
    fn briefs_are_never_locked_and_documents_are_objects() {
        assert_eq!(
            check_save(DocumentKind::FeatureBrief, &[], &json!({}), true),
            Err(Refusal::CannotEnforce("feature_brief"))
        );
        assert!(matches!(
            check_save(DocumentKind::Flow, &[], &json!([1]), false),
            Err(Refusal::Invalid(_))
        ));
    }
}
