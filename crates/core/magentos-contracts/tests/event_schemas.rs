//! Publishes the JSON Schema of each typed event payload to `docs/events/`.
//!
//! The files are the bus's contract with services outside this workspace.
//! `cargo test` rewrites them, and CI fails when the result differs from what
//! is committed, so a change to an event's shape is always a reviewed one.
//! Only the workspace build turns the `schemars` feature on.
#![cfg(feature = "schemars")]

use std::{collections::BTreeSet, fs, path::PathBuf};

use magentos_contracts::{
    analytics_event_schemas, reported_event_schemas, runner_host_event_schemas, task_event_schemas,
};

const SUFFIX: &str = ".schema.json";

#[test]
fn the_event_schemas_are_published() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/events");
    fs::create_dir_all(&dir).unwrap();

    let mut published = BTreeSet::new();
    for (event_type, schema) in task_event_schemas()
        .into_iter()
        .chain(reported_event_schemas())
        .chain(analytics_event_schemas())
        .chain(runner_host_event_schemas())
    {
        let name = format!("{event_type}{SUFFIX}");
        let text = serde_json::to_string_pretty(&schema).unwrap() + "\n";
        fs::write(dir.join(&name), text).unwrap();
        published.insert(name);
    }

    // An event dropped from the catalog loses its file too.
    for entry in fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(SUFFIX) && !published.contains(&name) {
            fs::remove_file(dir.join(name)).unwrap();
        }
    }
}
