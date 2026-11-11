//! Tool schemas sized for a small model, and the check that tells a model which
//! argument it got wrong.
//!
//! `schemars` writes a schema a validator likes: a `$schema` URL, a `$defs`
//! table, `default: null` on every optional field. A model reads all of it on
//! every `tools/list`, so [`compact`] inlines and drops what carries no
//! information. [`diagnose`] then reads that same compact schema to name the
//! first argument that does not fit it, so the error says what to change
//! instead of quoting a parser message.

use serde_json::Value;

use rmcp::model::JsonObject;

/// Longest echo of a received value in an error, in characters.
const RECEIVED_PREVIEW_CHARS: usize = 40;

/// The first argument that does not fit a tool's schema.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldProblem {
    /// Name of the argument.
    pub field: String,
    /// What the argument should be, with the schema's own description of it.
    pub expected: String,
    /// What it was instead. Never the value of an argument the tool does not take.
    pub received: String,
}

/// Inlines `$ref`s, then drops the `$schema`, `$defs`, `title`, and `default: null`
/// that a model has no use for. The schema keeps its meaning: only the text goes.
pub fn compact(mut schema: JsonObject) -> JsonObject {
    let defs = match schema.remove("$defs") {
        Some(Value::Object(defs)) => defs,
        _ => JsonObject::new(),
    };
    schema.remove("$schema");
    schema.remove("title");
    // The argument struct's doc comment ("Arguments of `task_list`"): no use to a model.
    schema.remove("description");
    let mut value = Value::Object(schema);
    tidy(&mut value, &defs);
    match value {
        Value::Object(schema) => schema,
        _ => unreachable!("an object stays an object"),
    }
}

fn tidy(value: &mut Value, defs: &JsonObject) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.remove("$ref") {
                let name = reference.rsplit('/').next().unwrap_or_default();
                if let Some(Value::Object(definition)) = defs.get(name) {
                    for (key, item) in definition {
                        // The definition's own description ("Opaque identifier
                        // for a TaskId resource") is noise next to the field's.
                        if key != "description" {
                            map.entry(key.clone()).or_insert_with(|| item.clone());
                        }
                    }
                }
            }
            if map.get("default") == Some(&Value::Null) {
                map.remove("default");
            }
            map.values_mut().for_each(|item| tidy(item, defs));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| tidy(item, defs)),
        _ => {}
    }
}

/// The first problem with `raw` under a compact `schema`, or `None` if it fits.
///
/// An argument the tool does not take comes first, then a missing required one,
/// then a value of the wrong type. Nothing is coerced: the string `"1"` is not
/// the integer `1`.
pub fn diagnose(schema: &JsonObject, raw: &JsonObject) -> Option<FieldProblem> {
    let none = JsonObject::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&none);

    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();

    if let Some(field) = raw.keys().find(|key| !properties.contains_key(*key)) {
        // The arguments the tool needs come first, then the optional ones.
        let optional = properties
            .keys()
            .map(String::as_str)
            .filter(|name| !required.contains(name));
        let names: Vec<&str> = required.iter().copied().chain(optional).collect();
        return Some(FieldProblem {
            field: field.clone(),
            expected: format!("one of: {}", names.join(", ")),
            // The value is not echoed: a model that smuggles a secret into an
            // unknown argument must not get it printed back into its context.
            received: "an argument this tool does not take".to_owned(),
        });
    }

    for name in required {
        if !raw.contains_key(name) {
            return Some(FieldProblem {
                field: name.to_owned(),
                expected: expected(&properties[name]),
                received: "missing".to_owned(),
            });
        }
    }

    properties.iter().find_map(|(name, property)| {
        let value = raw.get(name)?;
        (!fits(value, property)).then(|| FieldProblem {
            field: name.clone(),
            expected: expected(property),
            received: received(value),
        })
    })
}

/// Whether `value` satisfies `schema`'s type, format, and bounds.
fn fits(value: &Value, schema: &Value) -> bool {
    if let Some(alternatives) = schema.get("anyOf").and_then(Value::as_array) {
        return alternatives
            .iter()
            .any(|alternative| fits(value, alternative));
    }
    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(name)) => vec![name.as_str()],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => return true,
    };
    types.iter().any(|name| match *name {
        "null" => value.is_null(),
        "string" => value.as_str().is_some_and(|text| {
            schema.get("format").and_then(Value::as_str) != Some("uuid") || is_uuid(text)
        }),
        "integer" => fits_integer(value, schema),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        _ => true,
    })
}

fn fits_integer(value: &Value, schema: &Value) -> bool {
    let Some(number) = value
        .as_i64()
        .map(i128::from)
        .or_else(|| value.as_u64().map(i128::from))
    else {
        return false;
    };
    let minimum = schema.get("minimum").and_then(Value::as_i64);
    let upper = match schema.get("format").and_then(Value::as_str) {
        Some("uint32") => i128::from(u32::MAX),
        Some("int32") => i128::from(i32::MAX),
        _ => i128::from(i64::MAX),
    };
    minimum.is_none_or(|minimum| number >= i128::from(minimum)) && number <= upper
}

/// Eight, four, four, four, and twelve hexadecimal digits.
fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| {
            group.len() == length && group.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

/// What an argument should be: its type in words, then the schema's description.
fn expected(schema: &Value) -> String {
    let mut shapes = Vec::new();
    let mut nullable = false;
    collect_shapes(schema, &mut shapes, &mut nullable);
    let mut text = shapes.join(" or ");
    if nullable {
        text.push_str(" (or omit it)");
    }
    match schema.get("description").and_then(Value::as_str) {
        Some(description) => format!("{text}. {description}"),
        None => text,
    }
}

fn collect_shapes(schema: &Value, shapes: &mut Vec<String>, nullable: &mut bool) {
    if let Some(alternatives) = schema.get("anyOf").and_then(Value::as_array) {
        for alternative in alternatives {
            collect_shapes(alternative, shapes, nullable);
        }
        return;
    }
    let names: Vec<&str> = match schema.get("type") {
        Some(Value::String(name)) => vec![name.as_str()],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    for name in names {
        let shape = match name {
            "null" => {
                *nullable = true;
                continue;
            }
            "string" if schema.get("format").and_then(Value::as_str) == Some("uuid") => {
                "a UUID string".to_owned()
            }
            "integer" if schema.get("minimum").and_then(Value::as_i64) == Some(0) => {
                "a non-negative integer".to_owned()
            }
            "integer" => "an integer".to_owned(),
            "string" => "a string".to_owned(),
            "number" => "a number".to_owned(),
            "boolean" => "a boolean".to_owned(),
            "object" => "an object".to_owned(),
            "array" => "an array".to_owned(),
            other => other.to_owned(),
        };
        if !shapes.contains(&shape) {
            shapes.push(shape);
        }
    }
}

/// A value in words and, for a scalar, a short echo of it.
fn received(value: &Value) -> String {
    let kind = match value {
        Value::Null => return "null".to_owned(),
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => return "an array".to_owned(),
        Value::Object(_) => return "an object".to_owned(),
    };
    let text = value.to_string();
    if text.chars().count() > RECEIVED_PREVIEW_CHARS {
        let head: String = text.chars().take(RECEIVED_PREVIEW_CHARS).collect();
        format!("{kind} {head}…")
    } else {
        format!("{kind} {text}")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{FieldProblem, compact, diagnose};

    fn schema() -> super::JsonObject {
        compact(
            json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "title": "Args",
                "$defs": {"TaskId": {
                    "description": "Opaque identifier for a TaskId resource.",
                    "format": "uuid",
                    "type": "string",
                }},
                "type": "object",
                "additionalProperties": false,
                "required": ["task_id", "lease_epoch"],
                "properties": {
                    "task_id": {"$ref": "#/$defs/TaskId", "description": "Task to act on."},
                    "lease_epoch": {
                        "description": "The `lease_epoch` that `task_claim` returned.",
                        "format": "int64",
                        "type": "integer",
                    },
                    "requested_lease_seconds": {
                        "default": null,
                        "description": "Lease length in seconds.",
                        "format": "uint32",
                        "minimum": 0,
                        "type": ["integer", "null"],
                    },
                    "repository_id": {
                        "anyOf": [{"$ref": "#/$defs/TaskId"}, {"type": "null"}],
                        "default": null,
                        "description": "Only this repository.",
                    },
                },
            })
            .as_object()
            .unwrap()
            .clone(),
        )
    }

    fn raw(value: Value) -> super::JsonObject {
        value.as_object().unwrap().clone()
    }

    const ID: &str = "0d6d3ecf-1ac0-49db-a22d-504d03e1bc44";

    fn problem(arguments: Value) -> Option<FieldProblem> {
        diagnose(&schema(), &raw(arguments))
    }

    #[test]
    fn compacting_inlines_references_and_drops_what_a_model_cannot_use() {
        let schema = Value::Object(schema());

        assert!(schema.get("$schema").is_none());
        assert!(schema.get("$defs").is_none());
        assert!(schema.get("title").is_none());
        assert_eq!(
            schema["properties"]["task_id"],
            json!({"description": "Task to act on.", "format": "uuid", "type": "string"})
        );
        assert!(
            schema["properties"]["requested_lease_seconds"]
                .get("default")
                .is_none()
        );
        assert_eq!(
            schema["properties"]["repository_id"]["anyOf"][0],
            json!({"format": "uuid", "type": "string"})
        );
        assert_eq!(schema["additionalProperties"], false, "strictness stays");
    }

    #[test]
    fn arguments_that_fit_are_not_a_problem() {
        assert_eq!(problem(json!({"task_id": ID, "lease_epoch": 3})), None);
        assert_eq!(
            problem(json!({
                "task_id": ID,
                "lease_epoch": 3,
                "requested_lease_seconds": null,
                "repository_id": ID,
            })),
            None
        );
    }

    #[test]
    fn an_integer_sent_as_a_string_is_named_not_coerced() {
        let problem = problem(json!({"task_id": ID, "lease_epoch": "1"})).unwrap();

        assert_eq!(problem.field, "lease_epoch");
        assert_eq!(
            problem.expected,
            "an integer. The `lease_epoch` that `task_claim` returned."
        );
        assert_eq!(problem.received, "string \"1\"");
        for wrong in [json!(1.5), json!(true), json!([1]), json!(null)] {
            assert_eq!(
                self::problem(json!({"task_id": ID, "lease_epoch": wrong}))
                    .unwrap()
                    .field,
                "lease_epoch",
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_missing_required_argument_is_reported_as_missing() {
        let problem = problem(json!({"task_id": ID})).unwrap();

        assert_eq!(problem.field, "lease_epoch");
        assert_eq!(problem.received, "missing");
        assert!(problem.expected.starts_with("an integer."));
    }

    #[test]
    fn an_unknown_argument_is_named_and_its_value_is_never_echoed() {
        let problem = problem(json!({
            "task_id": ID,
            "lease_epoch": 1,
            "token": "mag_super_secret_value",
        }))
        .unwrap();

        assert_eq!(problem.field, "token");
        assert_eq!(
            problem.expected,
            "one of: task_id, lease_epoch, repository_id, requested_lease_seconds",
            "required arguments first"
        );
        assert!(!format!("{problem:?}").contains("mag_super_secret_value"));
    }

    #[test]
    fn a_task_id_must_be_a_uuid_and_an_epoch_within_range() {
        let bad_id = problem(json!({"task_id": "not-a-uuid", "lease_epoch": 1})).unwrap();
        assert_eq!(bad_id.field, "task_id");
        assert_eq!(bad_id.expected, "a UUID string. Task to act on.");
        assert_eq!(bad_id.received, "string \"not-a-uuid\"");

        for (value, fits) in [
            (json!(0), true),
            (json!(300), true),
            (json!(-5), false),
            (json!(u64::from(u32::MAX) + 1), false),
            (json!("60"), false),
        ] {
            let found = problem(json!({
                "task_id": ID,
                "lease_epoch": 1,
                "requested_lease_seconds": value,
            }));
            assert_eq!(found.is_none(), fits, "{value}");
            if let Some(found) = found {
                assert_eq!(found.field, "requested_lease_seconds");
                assert!(
                    found
                        .expected
                        .starts_with("a non-negative integer (or omit it)")
                );
            }
        }
    }

    #[test]
    fn a_long_value_is_cut_short_in_the_echo() {
        let long = "x".repeat(500);
        let problem = problem(json!({"task_id": long, "lease_epoch": 1})).unwrap();

        assert!(
            problem.received.chars().count() < 60,
            "{}",
            problem.received
        );
        assert!(problem.received.ends_with('…'));
    }
}
