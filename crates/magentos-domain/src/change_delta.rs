//! Field-level differences between two recorded row states.

use std::collections::BTreeMap;

use magentos_contracts::FieldChange;
use serde_json::{Map, Value};

/// Returns the fields that differ between two row states.
///
/// A missing state is an empty row, so an insert lists every non-null field
/// with a null `before`, and a delete mirrors that. Non-object states have no
/// fields and produce an empty delta.
pub fn field_delta(before: Option<&Value>, after: Option<&Value>) -> BTreeMap<String, FieldChange> {
    let empty = Map::new();
    let before = before.and_then(Value::as_object).unwrap_or(&empty);
    let after = after.and_then(Value::as_object).unwrap_or(&empty);

    before
        .keys()
        .chain(after.keys())
        .filter_map(|field| {
            let old = before.get(field).unwrap_or(&Value::Null);
            let new = after.get(field).unwrap_or(&Value::Null);
            (old != new).then(|| {
                let change = FieldChange {
                    before: old.clone(),
                    after: new.clone(),
                };
                (field.clone(), change)
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::field_delta;

    #[test]
    fn an_update_lists_only_the_changed_fields() {
        let before = json!({"title": "a", "status": "ready", "version": 1});
        let after = json!({"title": "a", "status": "claimed", "version": 2});

        let delta = field_delta(Some(&before), Some(&after));

        assert_eq!(delta.len(), 2);
        assert_eq!(delta["status"].before, "ready");
        assert_eq!(delta["status"].after, "claimed");
        assert_eq!(delta["version"].after, 2);
    }

    #[test]
    fn an_insert_lists_every_set_field() {
        let after = json!({"name": "a", "parent": null});

        let delta = field_delta(None, Some(&after));

        assert_eq!(delta.len(), 1);
        assert_eq!(delta["name"].before, Value::Null);
        assert_eq!(delta["name"].after, "a");
    }

    #[test]
    fn a_delete_lists_every_set_field() {
        let before = json!({"name": "a"});

        let delta = field_delta(Some(&before), None);

        assert_eq!(delta["name"].before, "a");
        assert_eq!(delta["name"].after, Value::Null);
    }

    #[test]
    fn a_column_added_between_states_counts_as_changed() {
        let before = json!({"name": "a"});
        let after = json!({"name": "a", "priority": 2});

        let delta = field_delta(Some(&before), Some(&after));

        assert_eq!(delta["priority"].before, Value::Null);
        assert_eq!(delta["priority"].after, 2);
    }

    #[test]
    fn nested_values_are_compared_whole() {
        let before = json!({"config": {"a": 1, "b": 2}});
        let after = json!({"config": {"a": 1, "b": 3}});

        let delta = field_delta(Some(&before), Some(&after));

        assert_eq!(delta["config"].after, json!({"a": 1, "b": 3}));
    }

    #[test]
    fn identical_states_have_no_delta() {
        let state = json!({"name": "a"});

        assert!(field_delta(Some(&state), Some(&state)).is_empty());
        assert!(field_delta(None, None).is_empty());
    }
}
