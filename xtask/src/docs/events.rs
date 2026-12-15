//! The event flow: the event types the code names, the stream they travel on,
//! who publishes to it, and who reads from it.
//!
//! The types are scanned from production source, as `"io.magentos.<aggregate>.
//! <event>.v<n>"` literals, and joined with the schemas of `docs/events`. The
//! publishers and consumers are stated in `annotations.toml`, because only
//! their authors know that a service publishes; the generator checks each
//! statement against the source and warns when the code has moved on.
//!
//! An event type assembled at run time with `format!` is not seen.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Map, json};

use super::{
    annotations::{self, Annotations},
    model::{Edge, Group, Layout, Model, Node, View, Warning},
};

/// The id of the view, which edges and nodes name.
pub const VIEW: &str = "events";

const PUBLISHERS: &str = "publishers";
const STREAM: &str = "stream";
const CONSUMERS: &str = "consumers";
const TYPES: &str = "types";

const PREFIX: &str = "io.magentos.";

/// Where the schemas of the event types are, relative to the workspace root.
const SCHEMAS: &str = "docs/events";

/// The stream a consumer reads when its configuration names none.
const STREAM_CONSTANT: &str = "DEFAULT_EVENT_STREAM";
/// The subjects the stream holds.
const SUBJECTS_CONSTANT: &str = "EVENT_SUBJECTS";

/// Production source of one crate file.
#[derive(Debug)]
pub struct Source {
    pub krate: String,
    /// From the workspace root, with `/`.
    pub path: String,
    /// Without the unit tests at its end.
    pub text: String,
}

/// Reads the production source of every workspace crate.
pub fn read_sources(root: &Path) -> Result<Vec<Source>, String> {
    let mut sources = Vec::new();
    let layers = sorted_entries(&root.join("crates"))?;
    for layer in layers.iter().filter(|path| path.is_dir()) {
        for krate in sorted_entries(layer)?.iter().filter(|path| path.is_dir()) {
            let name = krate
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut files = Vec::new();
            collect_rust_files(&krate.join("src"), &mut files);
            for file in files {
                let Ok(text) = fs::read_to_string(&file) else {
                    continue;
                };
                let relative = file.strip_prefix(root).unwrap_or(&file);
                sources.push(Source {
                    krate: name.clone(),
                    path: relative
                        .components()
                        .map(|part| part.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                    text: production(&text).to_owned(),
                });
            }
        }
    }
    Ok(sources)
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|error| format!("cannot read {}: {error}", dir.display()))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    entries.sort();
    Ok(entries)
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = sorted_entries(dir) else {
        return;
    };
    for path in entries {
        let name = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned());
        // A module of unit tests, which a `#[cfg(test)] mod tests;` declares.
        if name.as_deref() == Some("tests") {
            continue;
        }
        if path.is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

/// `text` up to an inline `#[cfg(test)] mod tests {`, where the unit tests
/// begin. A `mod tests;` that declares a file is not one.
pub(super) fn production(text: &str) -> &str {
    let mut offset = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if line.trim() == "#[cfg(test)]"
            && lines.peek().is_some_and(|next| {
                next.trim_start().starts_with("mod ") && next.trim_end().ends_with('{')
            })
        {
            return &text[..offset];
        }
        offset += line.len();
    }
    text
}

/// One event type, as the code names it.
#[derive(Debug, PartialEq, Eq)]
pub struct EventType {
    /// `io.magentos.task.claimed.v1`
    pub name: String,
    /// `task`; `analytics.alert` for `io.magentos.analytics.alert.fired.v1`.
    pub aggregate: String,
    pub event: String,
    pub version: u32,
}

/// Reads `io.magentos.<aggregate>.<event>.v<n>`.
fn parse_type(name: &str) -> Option<EventType> {
    let rest = name.strip_prefix(PREFIX)?;
    let parts: Vec<&str> = rest.split('.').collect();
    let (version, front) = parts.split_last()?;
    let version = version.strip_prefix('v')?.parse().ok()?;
    let (event, aggregate) = front.split_last()?;
    if aggregate.is_empty() {
        return None;
    }
    let valid = |part: &&str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    if !front.iter().all(valid) {
        return None;
    }
    Some(EventType {
        name: name.to_owned(),
        aggregate: aggregate.join("."),
        event: (*event).to_owned(),
        version,
    })
}

/// The event types named by string literals in `text`.
pub fn literals(text: &str) -> Vec<EventType> {
    let opening = format!("\"{PREFIX}");
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(&opening) {
        let after = &rest[at + 1..];
        let end = after.find('"').unwrap_or(after.len());
        if let Some(event) = parse_type(&after[..end]) {
            found.push(event);
        }
        rest = &after[end..];
    }
    found
}

/// A string constant's value: `const NAME: &str = "value";`.
pub(super) fn string_constant(text: &str, name: &str) -> Option<String> {
    let declaration = format!("const {name}:");
    text.lines()
        .filter(|line| line.contains(&declaration))
        .find_map(|line| {
            let (_, value) = line.split_once('=')?;
            let value = value.trim().strip_prefix('"')?;
            Some(value[..value.find('"')?].to_owned())
        })
}

/// Whether a NATS subject filter matches a subject: `*` is one token and `>`
/// every token that remains.
pub fn subject_matches(filter: &str, subject: &str) -> bool {
    let mut filter = filter.split('.');
    let mut subject = subject.split('.');
    loop {
        match (filter.next(), subject.next()) {
            (Some(">"), Some(_)) => return true,
            (Some("*"), Some(_)) => {}
            (Some(token), Some(other)) if token == other => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// The names of the schemas in `docs/events`.
pub fn schema_names(root: &Path) -> BTreeSet<String> {
    sorted_entries(&root.join(SCHEMAS))
        .unwrap_or_default()
        .iter()
        .filter_map(|path| {
            let file = path.file_name()?.to_string_lossy().into_owned();
            file.strip_suffix(".schema.json").map(str::to_owned)
        })
        .collect()
}

struct Found {
    event: EventType,
    crates: BTreeSet<String>,
    files: BTreeSet<String>,
}

/// Adds the events view to `model`.
pub fn add(
    model: &mut Model,
    sources: &[Source],
    schemas: &BTreeSet<String>,
    notes: &Annotations,
) -> Vec<Warning> {
    let mut warnings = Vec::new();

    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    for source in sources {
        for event in literals(&source.text) {
            let entry = found.entry(event.name.clone()).or_insert_with(|| Found {
                event,
                crates: BTreeSet::new(),
                files: BTreeSet::new(),
            });
            entry.crates.insert(source.krate.clone());
            entry.files.insert(source.path.clone());
        }
    }
    let mut aggregates: BTreeMap<&str, Vec<&Found>> = BTreeMap::new();
    for event in found.values() {
        aggregates
            .entry(&event.event.aggregate)
            .or_default()
            .push(event);
    }

    // The stream, from the constant every service that connects declares.
    let streams: BTreeSet<String> = sources
        .iter()
        .filter_map(|source| string_constant(&source.text, STREAM_CONSTANT))
        .collect();
    let subjects = sources
        .iter()
        .find_map(|source| string_constant(&source.text, SUBJECTS_CONSTANT));
    let stream = streams.iter().next().cloned();
    if streams.len() > 1 {
        warnings.push(Warning::new(
            "extractor",
            "events",
            format!("services disagree on the default stream: {streams:?}"),
        ));
    }
    let stream_id = stream.as_ref().map(|name| format!("stream:{name}"));
    match (&stream, &subjects) {
        (Some(name), subjects) => {
            let mut props = Map::new();
            props.insert("subjects".to_owned(), json!(subjects));
            props.insert("event_types".to_owned(), json!(found.len()));
            model.nodes.push(Node {
                id: format!("stream:{name}"),
                kind: "stream".to_owned(),
                view: VIEW.to_owned(),
                group: STREAM.to_owned(),
                label: name.clone(),
                summary: Some(
                    "The JetStream stream that holds every event, durably, for the services that read it."
                        .to_owned(),
                ),
                doc: Some("docs/events/README.md".to_owned()),
                props,
            });
        }
        (None, _) => warnings.push(Warning::new(
            "extractor",
            "events",
            format!("no `const {STREAM_CONSTANT}` names the stream"),
        )),
    }

    for (aggregate, events) in &aggregates {
        let note = notes.events.get(*aggregate);
        if note.is_none() {
            warnings.push(Warning::new(
                "missing-annotation",
                format!("event:{aggregate}"),
                format!("{} has no [events.{aggregate}]", annotations::PATH),
            ));
        }
        let listed: Vec<_> = events
            .iter()
            .map(|found| {
                json!({
                    "type": found.event.name,
                    "schema": schemas.contains(&found.event.name),
                    "named_in": found.crates,
                    "files": found.files,
                })
            })
            .collect();
        let mut props = Map::new();
        props.insert("events".to_owned(), json!(listed));
        model.nodes.push(Node {
            id: format!("event:{aggregate}"),
            kind: "aggregate".to_owned(),
            view: VIEW.to_owned(),
            group: TYPES.to_owned(),
            label: (*aggregate).to_owned(),
            summary: note.map(|note| note.summary.clone()),
            doc: note.and_then(|note| note.doc.clone()),
            props,
        });
    }
    for name in notes
        .events
        .keys()
        .filter(|name| !aggregates.contains_key(name.as_str()))
    {
        warnings.push(Warning::new(
            "stale-annotation",
            format!("event:{name}"),
            "the note describes an aggregate no event type names",
        ));
    }

    for publisher in &notes.publishers {
        let id = format!("publisher:{}", publisher.service);
        let publishes = sources.iter().any(|source| {
            source.krate == publisher.krate && source.text.to_lowercase().contains("jetstream")
        });
        if !publishes {
            warnings.push(Warning::new(
                "stale-annotation",
                &id,
                format!("{} no longer mentions JetStream", publisher.krate),
            ));
        }
        let mut props = Map::new();
        props.insert("crate".to_owned(), json!(publisher.krate));
        model.nodes.push(Node {
            id: id.clone(),
            kind: "publisher".to_owned(),
            view: VIEW.to_owned(),
            group: PUBLISHERS.to_owned(),
            label: publisher.service.clone(),
            summary: Some(publisher.summary.clone()),
            doc: publisher.doc.clone(),
            props,
        });
        push_edge(
            model,
            &id,
            &format!("service:{}", publisher.service),
            "runs-as",
            None,
        );
        if let Some(stream) = &stream_id {
            push_edge(model, &id, stream, "publishes", None);
        }
    }

    for consumer in &notes.consumers {
        let id = format!("consumer:{}", consumer.durable);
        let own: Vec<&Source> = sources
            .iter()
            .filter(|source| source.krate == consumer.krate)
            .collect();
        let shared: Vec<&Source> = sources
            .iter()
            .filter(|source| source.krate == "magentos-contracts")
            .collect();
        let named = |text: &str| {
            own.iter()
                .chain(&shared)
                .any(|source| source.text.contains(text))
        };
        if !own
            .iter()
            .any(|source| source.text.contains(&consumer.durable))
        {
            warnings.push(Warning::new(
                "stale-annotation",
                &id,
                format!(
                    "{} no longer names the durable `{}`",
                    consumer.krate, consumer.durable
                ),
            ));
        }
        for subject in &consumer.subjects {
            if !named(subject) {
                warnings.push(Warning::new(
                    "stale-annotation",
                    &id,
                    format!(
                        "neither {} nor magentos-contracts names the subject `{subject}`",
                        consumer.krate
                    ),
                ));
            }
        }
        let mut props = Map::new();
        props.insert("crate".to_owned(), json!(consumer.krate));
        props.insert("durable".to_owned(), json!(consumer.durable));
        props.insert("subjects".to_owned(), json!(consumer.subjects));
        model.nodes.push(Node {
            id: id.clone(),
            kind: "consumer".to_owned(),
            view: VIEW.to_owned(),
            group: CONSUMERS.to_owned(),
            label: format!("{} ({})", consumer.service, consumer.durable),
            summary: Some(consumer.summary.clone()),
            doc: consumer.doc.clone(),
            props,
        });
        push_edge(
            model,
            &id,
            &format!("service:{}", consumer.service),
            "runs-as",
            None,
        );
        if let Some(stream) = &stream_id {
            push_edge(
                model,
                stream,
                &id,
                "delivers",
                Some(consumer.subjects.join(", ")),
            );
        }
        // An aggregate the consumer filters for, unless it takes everything.
        for subject in consumer
            .subjects
            .iter()
            .filter(|s| Some(*s) != subjects.as_ref())
        {
            for (aggregate, events) in &aggregates {
                if events
                    .iter()
                    .any(|found| subject_matches(subject, &found.event.name))
                {
                    push_edge(
                        model,
                        &format!("event:{aggregate}"),
                        &id,
                        "consumed-by",
                        Some(subject.clone()),
                    );
                }
            }
        }
    }

    // A crate that consumes the stream but is not stated.
    let stated: BTreeSet<&str> = notes.consumers.iter().map(|c| c.krate.as_str()).collect();
    let consuming: BTreeSet<&str> = sources
        .iter()
        .filter(|source| source.text.contains("durable_name:"))
        .map(|source| source.krate.as_str())
        .collect();
    for krate in consuming.difference(&stated) {
        warnings.push(Warning::new(
            "missing-annotation",
            format!("consumer:{krate}"),
            format!(
                "{krate} creates a durable consumer, and {} has no [[consumers]] for it",
                annotations::PATH
            ),
        ));
    }

    model.views.push(View {
        id: VIEW.to_owned(),
        title: "Events".to_owned(),
        summary: "Event types by aggregate, the stream that carries them, and the services that publish and read it. An aggregate links to a consumer that filters for it.".to_owned(),
        layout: Layout::Lanes,
        groups: vec![
            Group {
                id: PUBLISHERS.to_owned(),
                label: "Publishers".to_owned(),
                summary: Some("Services that put events on the stream, from their outbox.".to_owned()),
            },
            Group {
                id: STREAM.to_owned(),
                label: "Stream".to_owned(),
                summary: None,
            },
            Group {
                id: CONSUMERS.to_owned(),
                label: "Consumers".to_owned(),
                summary: Some("Durable consumers, with the subjects they filter for.".to_owned()),
            },
            Group {
                id: TYPES.to_owned(),
                label: "Event types".to_owned(),
                summary: Some("By aggregate, as the code names them, with whether each has a schema in docs/events.".to_owned()),
            },
        ],
    });
    warnings
}

fn push_edge(model: &mut Model, from: &str, to: &str, kind: &str, label: Option<String>) {
    let duplicate = model.edges.iter().any(|edge| {
        edge.view == VIEW
            && edge.from == from
            && edge.to == to
            && edge.kind == kind
            && edge.label == label
    });
    if !duplicate {
        model.edges.push(Edge {
            from: from.to_owned(),
            to: to.to_owned(),
            kind: kind.to_owned(),
            view: VIEW.to_owned(),
            label,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(krate: &str, text: &str) -> Source {
        Source {
            krate: krate.to_owned(),
            path: format!("crates/x/{krate}/src/lib.rs"),
            text: production(text).to_owned(),
        }
    }

    fn sources() -> Vec<Source> {
        vec![
            source(
                "magentos-contracts",
                "pub const EVENT_SUBJECTS: &str = \"io.magentos.>\";\n\
                 pub const TASK_CLAIMED: &str = \"io.magentos.task.claimed.v1\";\n\
                 pub const TASK_FAILED: &str = \"io.magentos.task.failed.v1\";\n\
                 pub const ALERT: &str = \"io.magentos.analytics.alert.fired.v1\";\n\
                 pub const AGENT: &str = \"io.magentos.agent.created.v1\";\n",
            ),
            source(
                "magentos-storage",
                "fn queue() { emit(\"io.magentos.task.claimed.v1\"); }\n\
                 const LABEL: &str = \"io.magentos.shell.v1\";\n\
                 const TAG: &str = \"io.magentos.task.tag\";\n\
                 #[cfg(test)]\nmod tests {\n fn t() { \"io.magentos.test.only.v1\"; }\n}\n",
            ),
            source(
                "magentos-worker",
                "const DEFAULT_EVENT_STREAM: &str = \"MAGENTOS_EVENTS\";\nuse jetstream;\n",
            ),
            source(
                "magentos-identity",
                "pub const CONSUMER_NAME: &str = \"magentos-identity\";\n\
                 pub const SUBJECTS: [&str; 1] = [\"io.magentos.agent.>\"];\n\
                 const DEFAULT_EVENT_STREAM: &str = \"MAGENTOS_EVENTS\";\n\
                 let c = Config { durable_name: Some(x) };\n",
            ),
            source(
                "magentos-analytics",
                "const NAME: &str = \"magentos-analytics\";\n\
                 let c = Config { durable_name: Some(x), filter_subject: EVENT_SUBJECTS };\n",
            ),
        ]
    }

    fn model_of(notes: &str) -> (Model, Vec<Warning>) {
        let schemas = BTreeSet::from(["io.magentos.task.claimed.v1".to_owned()]);
        let notes: Annotations = toml::from_str(notes).unwrap();
        let mut model = Model::new();
        let warnings = add(&mut model, &sources(), &schemas, &notes);
        (model, warnings)
    }

    const NOTES: &str = r#"
[events.task]
summary = "Task lifecycle."
[[publishers]]
service = "worker"
crate = "magentos-worker"
summary = "Publishes the outbox."
[[consumers]]
service = "identity"
crate = "magentos-identity"
durable = "magentos-identity"
subjects = ["io.magentos.agent.>"]
summary = "Learns which agents exist."
[[consumers]]
service = "analytics"
crate = "magentos-analytics"
durable = "magentos-analytics"
subjects = ["io.magentos.>"]
summary = "Learns everything."
"#;

    #[test]
    fn reads_event_types_and_ignores_what_is_not_one() {
        let found = literals(
            "\"io.magentos.task.claimed.v1\" \"io.magentos.analytics.alert.fired.v1\" \
             \"io.magentos.shell.v1\" \"io.magentos.task.tag\" \"io.magentos.agent.>\" \
             \"io.magentos.Task.claimed.v1\" \"io.magentos.event_bus\"",
        );
        let names: Vec<_> = found.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "io.magentos.task.claimed.v1",
                "io.magentos.analytics.alert.fired.v1"
            ]
        );
        assert_eq!(found[1].aggregate, "analytics.alert");
        assert_eq!(found[1].event, "fired");
        assert_eq!(found[1].version, 1);
    }

    #[test]
    fn a_declared_test_module_does_not_end_the_file() {
        let text = "#[cfg(test)]\nmod tests;\nfn a() { \"io.magentos.x.y.v1\"; }\n";
        assert_eq!(literals(production(text)).len(), 1);
    }

    #[test]
    fn unit_tests_at_the_end_of_a_file_do_not_count() {
        let (model, _) = model_of("");
        assert!(model.nodes.iter().all(|node| node.id != "event:test"));
        let text = "fn a() { \"io.magentos.x.y.v1\"; }\n#[cfg(test)]\nfn only_this_fn() {}\nfn b() { \"io.magentos.z.w.v1\"; }\n";
        assert_eq!(literals(production(text)).len(), 2);
    }

    #[test]
    fn nats_subjects_match_by_token() {
        assert!(subject_matches(
            "io.magentos.>",
            "io.magentos.task.claimed.v1"
        ));
        assert!(subject_matches(
            "io.magentos.agent.>",
            "io.magentos.agent.created.v1"
        ));
        assert!(subject_matches(
            "io.magentos.*.created.v1",
            "io.magentos.agent.created.v1"
        ));
        assert!(subject_matches(
            "io.magentos.resource.deleted.v1",
            "io.magentos.resource.deleted.v1"
        ));
        assert!(!subject_matches(
            "io.magentos.agent.>",
            "io.magentos.task.claimed.v1"
        ));
        assert!(!subject_matches("io.magentos.agent.>", "io.magentos.agent"));
        assert!(!subject_matches(
            "io.magentos.task",
            "io.magentos.task.claimed.v1"
        ));
    }

    #[test]
    fn groups_types_by_aggregate_with_their_schema_and_crates() {
        let (model, _) = model_of(NOTES);
        let task = model.nodes.iter().find(|n| n.id == "event:task").unwrap();
        assert_eq!(task.summary.as_deref(), Some("Task lifecycle."));
        let events = task.props["events"].as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], "io.magentos.task.claimed.v1");
        assert_eq!(events[0]["schema"], true);
        assert_eq!(
            events[0]["named_in"],
            json!(["magentos-contracts", "magentos-storage"])
        );
        assert_eq!(events[1]["schema"], false);
        assert!(model.nodes.iter().any(|n| n.id == "event:analytics.alert"));
    }

    #[test]
    fn draws_the_stream_its_publishers_and_its_consumers() {
        let (model, _) = model_of(NOTES);
        let has = |from: &str, to: &str, kind: &str| {
            model
                .edges
                .iter()
                .any(|e| e.from == from && e.to == to && e.kind == kind)
        };
        assert!(has(
            "publisher:worker",
            "stream:MAGENTOS_EVENTS",
            "publishes"
        ));
        assert!(has(
            "stream:MAGENTOS_EVENTS",
            "consumer:magentos-identity",
            "delivers"
        ));
        assert!(has(
            "consumer:magentos-identity",
            "service:identity",
            "runs-as"
        ));
        // A filter links the aggregates it matches; one that takes everything links none.
        assert!(has(
            "event:agent",
            "consumer:magentos-identity",
            "consumed-by"
        ));
        assert!(!has(
            "event:task",
            "consumer:magentos-identity",
            "consumed-by"
        ));
        assert!(
            !model
                .edges
                .iter()
                .any(|e| e.to == "consumer:magentos-analytics" && e.kind == "consumed-by")
        );
    }

    #[test]
    fn warns_when_a_statement_no_longer_matches_the_source() {
        let (_, quiet) = model_of(NOTES);
        assert!(
            quiet.iter().all(|w| w.kind != "stale-annotation"),
            "{quiet:?}"
        );

        let (_, warnings) = model_of(
            r#"
[events.gone]
summary = "No such aggregate."
[[publishers]]
service = "identity"
crate = "magentos-storage"
summary = "Does not mention JetStream."
[[consumers]]
service = "identity"
crate = "magentos-identity"
durable = "renamed-consumer"
subjects = ["io.magentos.nowhere.>"]
summary = "Both strings are gone."
"#,
        );
        let stale: Vec<_> = warnings
            .iter()
            .filter(|w| w.kind == "stale-annotation")
            .collect();
        assert_eq!(stale.len(), 4, "{stale:?}");
        let missing: Vec<_> = warnings
            .iter()
            .filter(|w| w.kind == "missing-annotation")
            .map(|w| w.subject.as_str())
            .collect();
        // A durable consumer in the code the notes do not state.
        assert!(missing.contains(&"consumer:magentos-analytics"));
        assert!(missing.contains(&"event:task"));
    }

    #[test]
    fn reads_the_real_tree() {
        let root = crate::workspace_root();
        let sources = read_sources(&root).expect("sources read");
        assert!(
            sources
                .iter()
                .all(|source| !source.path.contains("/tests/"))
        );
        let schemas = schema_names(&root);
        assert!(schemas.contains("io.magentos.task.claimed.v1"));
        let mut model = Model::new();
        let warnings = add(&mut model, &sources, &schemas, &Annotations::default());
        assert!(
            warnings.iter().all(|w| w.kind != "extractor"),
            "{warnings:?}"
        );
        assert!(model.nodes.iter().any(|n| n.id == "stream:MAGENTOS_EVENTS"));
        assert!(model.nodes.iter().any(|n| n.id == "event:task"));
        for schema in &schemas {
            let found = sources
                .iter()
                .any(|s| s.text.contains(&format!("\"{schema}\"")));
            assert!(found, "{schema} has a schema but no source names it");
        }
    }
}
