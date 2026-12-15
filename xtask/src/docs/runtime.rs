//! The runtime topology: the services of `compose.yaml`, what they start
//! after, which address of another service each one is given, the databases
//! they connect to, the volumes they mount, and which crate each image runs.
//!
//! Compose carries local-development credentials, so the model keeps names
//! only: the names of environment variables, never their values, and never
//! the user and password of a database URL.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde_json::{Map, Value as Json, json};
use serde_yaml_ng::Value;

use super::{
    annotations::{self, Annotations},
    model::{Edge, Group, Layout, Model, Node, View, Warning},
};

/// The id of the view, which edges, nodes, and rules name.
pub const VIEW: &str = "runtime";

const SERVICES: &str = "services";
const INFRASTRUCTURE: &str = "infrastructure";
const DATA: &str = "data";

/// Where Compose is, relative to the workspace root.
const COMPOSE: &str = "compose.yaml";

#[derive(Debug)]
pub struct Compose {
    pub services: Vec<Service>,
    /// The named volumes.
    pub volumes: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Service {
    pub name: String,
    pub image: Option<String>,
    pub build: Option<Build>,
    pub profiles: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub ports: Vec<String>,
    pub depends_on: Vec<Dependency>,
    pub networks: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub mounts: Vec<Mount>,
    pub restart: Option<String>,
    pub read_only: bool,
    pub cap_drop: Vec<String>,
    pub security_opt: Vec<String>,
    pub healthcheck: bool,
    pub limits: Vec<String>,
    /// The workspace binaries its image copies in, from its Dockerfile.
    pub binaries: Vec<String>,
}

#[derive(Debug)]
pub struct Build {
    pub context: String,
    pub dockerfile: String,
    pub target: Option<String>,
}

#[derive(Debug)]
pub struct Dependency {
    pub name: String,
    pub condition: Option<String>,
    pub required: bool,
}

#[derive(Debug)]
pub struct Mount {
    pub source: String,
    pub target: String,
    pub read_only: bool,
}

/// Reads a Compose file.
pub fn parse_compose(text: &str) -> Result<Compose, String> {
    let document: Value = serde_yaml_ng::from_str(text)
        .map_err(|error| format!("cannot parse {COMPOSE}: {error}"))?;
    let services = document
        .get("services")
        .and_then(Value::as_mapping)
        .ok_or_else(|| format!("{COMPOSE} has no services"))?;
    let volumes = document
        .get("volumes")
        .and_then(Value::as_mapping)
        .map(|volumes| volumes.keys().filter_map(scalar).collect())
        .unwrap_or_default();
    let services = services
        .iter()
        .filter_map(|(name, definition)| Some(parse_service(scalar(name)?, definition)))
        .collect();
    Ok(Compose { services, volumes })
}

fn parse_service(name: String, definition: &Value) -> Service {
    let build = definition.get("build").map(|build| match build {
        Value::String(context) => Build {
            context: context.clone(),
            dockerfile: "Dockerfile".to_owned(),
            target: None,
        },
        _ => Build {
            context: build
                .get("context")
                .and_then(scalar)
                .unwrap_or_else(|| ".".to_owned()),
            dockerfile: build
                .get("dockerfile")
                .and_then(scalar)
                .unwrap_or_else(|| "Dockerfile".to_owned()),
            target: build.get("target").and_then(scalar),
        },
    });
    let limits = ["pids_limit", "mem_limit"]
        .iter()
        .filter_map(|key| Some(format!("{key} {}", definition.get(key).and_then(scalar)?)))
        .collect();
    Service {
        name,
        image: definition.get("image").and_then(scalar),
        build,
        profiles: strings(definition.get("profiles")),
        labels: pairs(definition.get("labels")),
        ports: strings(definition.get("ports")),
        depends_on: dependencies(definition.get("depends_on")),
        networks: names(definition.get("networks")),
        environment: pairs(definition.get("environment")),
        mounts: mounts(definition.get("volumes")),
        restart: definition.get("restart").and_then(scalar),
        read_only: definition
            .get("read_only")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        cap_drop: strings(definition.get("cap_drop")),
        security_opt: strings(definition.get("security_opt")),
        healthcheck: definition
            .get("healthcheck")
            .is_some_and(|check| check.get("disable").and_then(Value::as_bool) != Some(true)),
        limits,
        binaries: Vec::new(),
    }
}

/// A string, number, or boolean as text.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_sequence)
        .map(|items| items.iter().filter_map(scalar).collect())
        .unwrap_or_default()
}

/// The names in a list, or the keys of a map.
fn names(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Mapping(map)) => map.keys().filter_map(scalar).collect(),
        other => strings(other),
    }
}

/// `KEY: value` pairs, written as a map or as a list of `KEY=value`.
fn pairs(value: Option<&Value>) -> BTreeMap<String, String> {
    match value {
        Some(Value::Mapping(map)) => map
            .iter()
            .filter_map(|(key, value)| Some((scalar(key)?, scalar(value).unwrap_or_default())))
            .collect(),
        other => strings(other)
            .into_iter()
            .map(|item| match item.split_once('=') {
                Some((key, value)) => (key.to_owned(), value.to_owned()),
                None => (item, String::new()),
            })
            .collect(),
    }
}

fn dependencies(value: Option<&Value>) -> Vec<Dependency> {
    match value {
        Some(Value::Mapping(map)) => map
            .iter()
            .filter_map(|(name, options)| {
                Some(Dependency {
                    name: scalar(name)?,
                    condition: options.get("condition").and_then(scalar),
                    required: options
                        .get("required")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                })
            })
            .collect(),
        other => strings(other)
            .into_iter()
            .map(|name| Dependency {
                name,
                condition: None,
                required: true,
            })
            .collect(),
    }
}

fn mounts(value: Option<&Value>) -> Vec<Mount> {
    let Some(items) = value.and_then(Value::as_sequence) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(short) => {
                let mut parts = short.split(':');
                let source = parts.next()?;
                let target = parts.next()?;
                Some(Mount {
                    source: source.to_owned(),
                    target: target.to_owned(),
                    read_only: parts
                        .next()
                        .is_some_and(|options| options.split(',').any(|o| o == "ro")),
                })
            }
            long => Some(Mount {
                source: long.get("source").and_then(scalar)?,
                target: long.get("target").and_then(scalar)?,
                read_only: long
                    .get("read_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            }),
        })
        .collect()
}

/// One `FROM` of a Dockerfile, with the workspace binaries it copies in.
#[derive(Debug, PartialEq, Eq)]
pub struct Stage {
    pub name: Option<String>,
    pub binaries: Vec<String>,
}

/// The stages of a Dockerfile and the `binaries` each copies from another
/// stage. A stage built `FROM` an earlier one keeps what that one copied.
pub fn dockerfile_stages(text: &str, binaries: &BTreeSet<&str>) -> Vec<Stage> {
    let mut stages: Vec<Stage> = Vec::new();
    let mut joined = String::new();
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        match line.strip_suffix('\\') {
            Some(start) => {
                joined.push_str(start);
                joined.push(' ');
            }
            None => {
                joined.push_str(line);
                lines.push(std::mem::take(&mut joined));
            }
        }
    }
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some((instruction, arguments)) = words.split_first() else {
            continue;
        };
        match instruction.to_ascii_uppercase().as_str() {
            "FROM" => {
                let positional: Vec<&str> = arguments
                    .iter()
                    .copied()
                    .filter(|word| !word.starts_with("--"))
                    .collect();
                let name = positional
                    .iter()
                    .position(|word| word.eq_ignore_ascii_case("as"))
                    .and_then(|at| positional.get(at + 1))
                    .map(|name| (*name).to_owned());
                let inherited = positional
                    .first()
                    .and_then(|base| {
                        stages
                            .iter()
                            .find(|stage| stage.name.as_deref() == Some(base))
                    })
                    .map(|stage| stage.binaries.clone())
                    .unwrap_or_default();
                stages.push(Stage {
                    name,
                    binaries: inherited,
                });
            }
            "COPY" if arguments.iter().any(|word| word.starts_with("--from=")) => {
                let positional: Vec<&str> = arguments
                    .iter()
                    .copied()
                    .filter(|word| !word.starts_with("--"))
                    .collect();
                let sources = positional
                    .split_last()
                    .map_or(&[][..], |(_, sources)| sources);
                if let Some(stage) = stages.last_mut() {
                    for source in sources {
                        let file = source.rsplit('/').next().unwrap_or(source);
                        if binaries.contains(file)
                            && !stage.binaries.iter().any(|seen| seen == file)
                        {
                            stage.binaries.push(file.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    stages
}

/// Reads Compose and the Dockerfiles it builds, and resolves each service to
/// the binaries its image runs. A Dockerfile that cannot be read is a warning.
pub fn load(root: &Path, binaries: &BTreeSet<&str>) -> Result<(Compose, Vec<Warning>), String> {
    let text = fs::read_to_string(root.join(COMPOSE))
        .map_err(|error| format!("cannot read {COMPOSE}: {error}"))?;
    let mut compose = parse_compose(&text)?;
    let mut warnings = Vec::new();
    for service in &mut compose.services {
        let Some(build) = &service.build else {
            continue;
        };
        let path = root.join(&build.context).join(&build.dockerfile);
        let stages = match fs::read_to_string(&path) {
            Ok(text) => dockerfile_stages(&text, binaries),
            Err(error) => {
                warnings.push(Warning::new(
                    "extractor",
                    format!("service:{}", service.name),
                    format!("cannot read its Dockerfile {}: {error}", path.display()),
                ));
                continue;
            }
        };
        let stage = match &build.target {
            Some(target) => stages
                .iter()
                .find(|stage| stage.name.as_deref() == Some(target)),
            None => stages.last(),
        };
        match stage {
            Some(stage) => service.binaries.clone_from(&stage.binaries),
            None => warnings.push(Warning::new(
                "extractor",
                format!("service:{}", service.name),
                "its Dockerfile has no stage for the build target",
            )),
        }
    }
    Ok((compose, warnings))
}

/// An address inside a value: `http://identity:8085/x` or a database URL.
struct Reference<'a> {
    scheme: &'static str,
    host: &'a str,
    /// What follows the host, without the leading `/`.
    path: &'a str,
}

const SCHEMES: [&str; 5] = [
    "http://",
    "https://",
    "nats://",
    "postgres://",
    "postgresql://",
];
const END_OF_ADDRESS: [char; 7] = ['/', '?', '#', ' ', '"', '\'', '}'];

/// The addresses in `value`. The user and password of a URL are skipped here
/// and never reach the model.
fn references(value: &str) -> Vec<Reference<'_>> {
    let mut found = Vec::new();
    for scheme in SCHEMES {
        let mut rest = value;
        while let Some(at) = rest.find(scheme) {
            let after = &rest[at + scheme.len()..];
            let end = after.find(END_OF_ADDRESS).unwrap_or(after.len());
            let authority = &after[..end];
            let host_and_port = authority.rsplit('@').next().unwrap_or(authority);
            let host = host_and_port.split(':').next().unwrap_or(host_and_port);
            let path = after[end..]
                .trim_start_matches('/')
                .split(['?', '#', ' ', '"', '\'', '}', ','])
                .next()
                .unwrap_or_default();
            found.push(Reference {
                scheme: scheme.trim_end_matches("://"),
                host,
                path,
            });
            rest = &after[end..];
        }
    }
    found
}

fn push_edge(model: &mut Model, from: &str, to: &str, kind: &str, label: Option<String>) {
    if let Some(edge) = model
        .edges
        .iter_mut()
        .find(|edge| edge.view == VIEW && edge.from == from && edge.to == to && edge.kind == kind)
    {
        edge.label = match (edge.label.take(), label) {
            (Some(seen), Some(new)) if seen != new && !seen.split(", ").any(|part| part == new) => {
                Some(format!("{seen}, {new}"))
            }
            (seen, new) => seen.or(new),
        };
        return;
    }
    model.edges.push(Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        kind: kind.to_owned(),
        view: VIEW.to_owned(),
        label,
    });
}

/// Adds the runtime view to `model`. `binary_crates` names the crate that
/// builds each binary, so a service can point at the code it runs.
pub fn add(
    model: &mut Model,
    compose: &Compose,
    binary_crates: &BTreeMap<String, String>,
    notes: &Annotations,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    let names: BTreeSet<&str> = compose
        .services
        .iter()
        .map(|service| service.name.as_str())
        .collect();
    let volumes: BTreeSet<&str> = compose.volumes.iter().map(String::as_str).collect();
    let mut databases: BTreeMap<String, String> = BTreeMap::new();

    for service in &compose.services {
        let id = format!("service:{}", service.name);
        let note = notes.services.get(&service.name);
        if note.is_none() {
            warnings.push(Warning::new(
                "missing-annotation",
                &id,
                format!("{} has no [services.{}]", annotations::PATH, service.name),
            ));
        }
        let bind_mounts: Vec<String> = service
            .mounts
            .iter()
            .filter(|mount| !volumes.contains(mount.source.as_str()))
            .map(|mount| {
                let mode = if mount.read_only { " (read-only)" } else { "" };
                format!("{} to {}{mode}", mount.source, mount.target)
            })
            .collect();
        let mut hardening = Vec::new();
        if service.read_only {
            hardening.push("read-only filesystem".to_owned());
        }
        if service
            .cap_drop
            .iter()
            .any(|capability| capability == "ALL")
        {
            hardening.push("all capabilities dropped".to_owned());
        }
        if service
            .security_opt
            .iter()
            .any(|option| option.starts_with("no-new-privileges"))
        {
            hardening.push("no new privileges".to_owned());
        }
        hardening.extend(service.limits.iter().cloned());

        let mut props = Map::new();
        let mut set = |key: &str, value: Json| {
            let empty = match &value {
                Json::Null => true,
                Json::Array(items) => items.is_empty(),
                Json::Bool(flag) => !flag,
                _ => false,
            };
            if !empty {
                props.insert(key.to_owned(), value);
            }
        };
        set("image", json!(service.image));
        set(
            "build_target",
            json!(
                service
                    .build
                    .as_ref()
                    .and_then(|build| build.target.clone())
            ),
        );
        set(
            "component",
            json!(service.labels.get("io.magentos.component")),
        );
        set("profiles", json!(service.profiles));
        set("opt_in", json!(!service.profiles.is_empty()));
        set("ports", json!(service.ports));
        set("networks", json!(service.networks));
        set(
            "environment",
            json!(service.environment.keys().collect::<Vec<_>>()),
        );
        set("bind_mounts", json!(bind_mounts));
        set("restart", json!(service.restart));
        set("healthcheck", json!(service.healthcheck));
        set("hardening", json!(hardening));
        model.nodes.push(Node {
            id: id.clone(),
            kind: "service".to_owned(),
            view: VIEW.to_owned(),
            group: if service.build.is_some() {
                SERVICES
            } else {
                INFRASTRUCTURE
            }
            .to_owned(),
            label: service.name.clone(),
            summary: note.map(|note| note.summary.clone()),
            doc: note.and_then(|note| note.doc.clone()),
            props,
        });

        for dependency in &service.depends_on {
            if !names.contains(dependency.name.as_str()) {
                continue;
            }
            let mut label = dependency.condition.clone().unwrap_or_default();
            if !dependency.required {
                label.push_str(if label.is_empty() {
                    "optional"
                } else {
                    " (optional)"
                });
            }
            push_edge(
                model,
                &id,
                &format!("service:{}", dependency.name),
                "starts-after",
                (!label.is_empty()).then_some(label),
            );
        }
        for (variable, value) in &service.environment {
            for reference in references(value) {
                match reference.scheme {
                    "postgres" | "postgresql" if names.contains(reference.host) => {
                        let database = reference.path.to_owned();
                        if !database.is_empty() {
                            push_edge(
                                model,
                                &id,
                                &format!("database:{database}"),
                                "database",
                                Some(variable.clone()),
                            );
                            databases.insert(database, reference.host.to_owned());
                        }
                    }
                    "http" | "https" | "nats"
                        if names.contains(reference.host) && reference.host != service.name =>
                    {
                        let kind = if reference.scheme == "nats" {
                            "nats"
                        } else {
                            "http"
                        };
                        push_edge(
                            model,
                            &id,
                            &format!("service:{}", reference.host),
                            kind,
                            Some(variable.clone()),
                        );
                    }
                    _ => {}
                }
            }
        }
        for mount in &service.mounts {
            if volumes.contains(mount.source.as_str()) {
                let mode = if mount.read_only { ", read-only" } else { "" };
                push_edge(
                    model,
                    &id,
                    &format!("volume:{}", mount.source),
                    "mounts",
                    Some(format!("{}{mode}", mount.target)),
                );
            }
        }
        for binary in &service.binaries {
            if let Some(krate) = binary_crates.get(binary) {
                push_edge(model, &id, &format!("crate:{krate}"), "built-from", None);
            }
        }
    }

    for (database, server) in &databases {
        let note = notes.databases.get(database);
        if note.is_none() {
            warnings.push(Warning::new(
                "missing-annotation",
                format!("database:{database}"),
                format!("{} has no [databases.{database}]", annotations::PATH),
            ));
        }
        let mut props = Map::new();
        props.insert("server".to_owned(), json!(server));
        model.nodes.push(Node {
            id: format!("database:{database}"),
            kind: "database".to_owned(),
            view: VIEW.to_owned(),
            group: DATA.to_owned(),
            label: database.clone(),
            summary: note.map(|note| note.summary.clone()),
            doc: note.and_then(|note| note.doc.clone()),
            props,
        });
    }
    for volume in &compose.volumes {
        model.nodes.push(Node {
            id: format!("volume:{volume}"),
            kind: "volume".to_owned(),
            view: VIEW.to_owned(),
            group: DATA.to_owned(),
            label: volume.clone(),
            summary: None,
            doc: None,
            props: Map::new(),
        });
    }
    for name in notes
        .services
        .keys()
        .filter(|name| !names.contains(name.as_str()))
    {
        warnings.push(Warning::new(
            "stale-annotation",
            format!("service:{name}"),
            "the note describes a service that is not in Compose",
        ));
    }
    for name in notes
        .databases
        .keys()
        .filter(|name| !databases.contains_key(*name))
    {
        warnings.push(Warning::new(
            "stale-annotation",
            format!("database:{name}"),
            "the note describes a database no service connects to",
        ));
    }

    model.views.push(View {
        id: VIEW.to_owned(),
        title: "Runtime".to_owned(),
        summary: "The services of compose.yaml, with what each starts after, the addresses it is given, its databases and volumes, and the crate it runs. Opt-in services have a profile.".to_owned(),
        layout: Layout::Lanes,
        groups: vec![
            Group {
                id: SERVICES.to_owned(),
                label: "Magentos services".to_owned(),
                summary: Some("Built from this repository.".to_owned()),
            },
            Group {
                id: INFRASTRUCTURE.to_owned(),
                label: "Infrastructure".to_owned(),
                summary: Some("Images pulled as they are.".to_owned()),
            },
            Group {
                id: DATA.to_owned(),
                label: "Data".to_owned(),
                summary: Some("The databases services connect to, and the named volumes.".to_owned()),
            },
        ],
    });
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPOSE_FILE: &str = r#"
services:
  postgres:
    image: postgres:17-alpine
    environment:
      POSTGRES_PASSWORD: hunter2-never-shown
    volumes:
      - postgres-data:/var/lib/postgresql/data
  nats:
    image: nats:2.11-alpine
  api:
    build:
      context: .
      target: api
    labels:
      io.magentos.component: api
    environment:
      DATABASE_URL: postgres://app:s3cret-pw@postgres:5432/magentos
      MAGENTOS_IDENTITY_URL: http://identity:8085
      MAGENTOS_IDENTITY_ISSUER: ${MAGENTOS_PUBLIC_URL:-http://127.0.0.1:8080}/identity
      MAGENTOS_OPENBAO_URL: http://openbao:8200
      MAGENTOS_UNKNOWN_URL: http://elsewhere.example:80
    depends_on:
      postgres:
        condition: service_healthy
      identity:
        condition: service_started
      openbao-init:
        condition: service_completed_successfully
        required: false
    volumes:
      - git-mirrors:/var/lib/magentos/git
      - ./docker/openbao:/etc/openbao:ro
    ports:
      - "8080:8080"
  identity:
    build:
      context: .
      target: identity
    environment:
      DATABASE_URL: postgres://app:s3cret-pw@postgres:5432/magentos_identity
      MAGENTOS_NATS_URL: nats://nats:4222
    depends_on: [postgres, nats]
  worker:
    build:
      context: .
      target: worker
    environment:
      - DATABASE_URL=postgres://app:s3cret-pw@postgres:5432/magentos
      - MAGENTOS_NATS_URL=nats://nats:4222
  web:
    build:
      context: .
      target: web-server
    profiles: ["console"]
  openbao-init:
    profiles: ["secrets"]
    image: openbao/openbao:2
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    mem_limit: 1g
    healthcheck:
      test: ["CMD", "true"]
volumes:
  git-mirrors:
  postgres-data:
"#;

    const DOCKERFILE: &str = "\
FROM rust AS builder
RUN cargo build \\
    --package magentos-api
FROM debian AS worker
COPY --from=builder /out/magentos-worker /usr/local/bin/magentos-worker
FROM debian AS identity
COPY --from=builder /out/magentos-identity /usr/local/bin/magentos-identity
FROM nginx AS web-server
COPY --from=web /app/dist /usr/share/nginx/html
FROM debian AS api
# comment
COPY --from=builder /out/magentos-api /usr/local/bin/magentos-api
";

    fn binaries() -> BTreeSet<&'static str> {
        ["magentos-api", "magentos-identity", "magentos-worker"].into()
    }

    fn crates() -> BTreeMap<String, String> {
        binaries()
            .into_iter()
            .map(|b| (b.to_owned(), b.to_owned()))
            .collect()
    }

    fn compose() -> Compose {
        let mut compose = parse_compose(COMPOSE_FILE).unwrap();
        let stages = dockerfile_stages(DOCKERFILE, &binaries());
        for service in &mut compose.services {
            let Some(target) = service
                .build
                .as_ref()
                .and_then(|build| build.target.clone())
            else {
                continue;
            };
            if let Some(stage) = stages.iter().find(|s| s.name.as_deref() == Some(&target)) {
                service.binaries.clone_from(&stage.binaries);
            }
        }
        compose
    }

    fn model_of(notes: &str) -> (Model, Vec<Warning>) {
        let mut model = Model::new();
        let notes: Annotations = toml::from_str(notes).unwrap();
        let warnings = add(&mut model, &compose(), &crates(), &notes);
        (model, warnings)
    }

    fn edge<'a>(model: &'a Model, from: &str, to: &str, kind: &str) -> Option<&'a Edge> {
        model
            .edges
            .iter()
            .find(|e| e.from == from && e.to == to && e.kind == kind)
    }

    fn node<'a>(model: &'a Model, id: &str) -> &'a Node {
        model
            .nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("no node {id}"))
    }

    #[test]
    fn built_services_are_magentos_and_pulled_images_are_infrastructure() {
        let (model, _) = model_of("");
        assert_eq!(node(&model, "service:api").group, "services");
        assert_eq!(node(&model, "service:postgres").group, "infrastructure");
        assert_eq!(node(&model, "volume:postgres-data").group, "data");
        assert_eq!(
            node(&model, "service:web").props["profiles"],
            json!(["console"])
        );
        assert_eq!(node(&model, "service:web").props["opt_in"], json!(true));
        assert!(!node(&model, "service:api").props.contains_key("opt_in"));
    }

    #[test]
    fn an_address_that_names_a_service_is_an_edge_and_others_are_not() {
        let (model, _) = model_of("");
        let to_identity = edge(&model, "service:api", "service:identity", "http").unwrap();
        assert_eq!(to_identity.label.as_deref(), Some("MAGENTOS_IDENTITY_URL"));
        assert!(edge(&model, "service:identity", "service:nats", "nats").is_some());
        assert!(edge(&model, "service:worker", "service:nats", "nats").is_some());
        // The default of ${VAR:-http://127.0.0.1:8080} and an outside host name nothing.
        let from_api = model
            .edges
            .iter()
            .filter(|e| e.from == "service:api" && e.kind == "http");
        // Only identity: this Compose does not define openbao.
        assert_eq!(from_api.count(), 1);
    }

    #[test]
    fn databases_are_shared_or_owned_as_the_urls_say() {
        let (model, _) = model_of("");
        assert!(edge(&model, "service:api", "database:magentos", "database").is_some());
        assert!(edge(&model, "service:worker", "database:magentos", "database").is_some());
        assert!(
            edge(
                &model,
                "service:identity",
                "database:magentos_identity",
                "database"
            )
            .is_some()
        );
        assert!(
            edge(
                &model,
                "service:worker",
                "database:magentos_identity",
                "database"
            )
            .is_none()
        );
        assert_eq!(
            node(&model, "database:magentos").props["server"],
            json!("postgres")
        );
    }

    #[test]
    fn start_order_keeps_its_condition_and_whether_it_is_optional() {
        let (model, _) = model_of("");
        let healthy = edge(&model, "service:api", "service:postgres", "starts-after").unwrap();
        assert_eq!(healthy.label.as_deref(), Some("service_healthy"));
        let optional = edge(
            &model,
            "service:api",
            "service:openbao-init",
            "starts-after",
        )
        .unwrap();
        assert_eq!(
            optional.label.as_deref(),
            Some("service_completed_successfully (optional)")
        );
        assert!(edge(&model, "service:identity", "service:nats", "starts-after").is_some());
    }

    #[test]
    fn named_volumes_are_edges_and_bind_mounts_are_facts() {
        let (model, _) = model_of("");
        let mount = edge(&model, "service:api", "volume:git-mirrors", "mounts").unwrap();
        assert_eq!(mount.label.as_deref(), Some("/var/lib/magentos/git"));
        assert_eq!(
            node(&model, "service:api").props["bind_mounts"],
            json!(["./docker/openbao to /etc/openbao (read-only)"])
        );
    }

    #[test]
    fn a_service_points_at_the_crate_whose_binary_its_image_runs() {
        let (model, _) = model_of("");
        assert!(edge(&model, "service:api", "crate:magentos-api", "built-from").is_some());
        assert!(
            edge(
                &model,
                "service:worker",
                "crate:magentos-worker",
                "built-from"
            )
            .is_some()
        );
        // `api` is built FROM a stage that copies no other binary; `web-server` runs none.
        assert!(
            model
                .edges
                .iter()
                .all(|e| !(e.from == "service:web" && e.kind == "built-from"))
        );
    }

    #[test]
    fn dockerfile_stages_inherit_and_join_continued_lines() {
        let stages = dockerfile_stages(
            "FROM a AS base\nCOPY --from=b /out/magentos-api \\\n  /usr/bin/\nFROM base AS child\nFROM c\n",
            &binaries(),
        );
        assert_eq!(stages.len(), 3);
        assert_eq!(stages[0].binaries, ["magentos-api"]);
        assert_eq!(stages[1].binaries, ["magentos-api"]);
        assert_eq!(stages[2].name, None);
        assert!(stages[2].binaries.is_empty());
    }

    #[test]
    fn hardening_is_read_from_the_facts() {
        let (model, _) = model_of("");
        assert_eq!(
            node(&model, "service:openbao-init").props["hardening"],
            json!([
                "read-only filesystem",
                "all capabilities dropped",
                "no new privileges",
                "mem_limit 1g"
            ])
        );
        assert_eq!(
            node(&model, "service:openbao-init").props["healthcheck"],
            json!(true)
        );
    }

    #[test]
    fn no_value_and_no_credential_reaches_the_model() {
        let (model, _) = model_of("");
        let json = serde_json::to_string(&model).unwrap();
        for secret in ["hunter2-never-shown", "s3cret-pw", "app:s3cret"] {
            assert!(!json.contains(secret), "{secret} leaked");
        }
        assert_eq!(
            node(&model, "service:postgres").props["environment"],
            json!(["POSTGRES_PASSWORD"])
        );
    }

    #[test]
    fn warns_about_what_is_not_explained_and_what_is_gone() {
        let (_, warnings) = model_of(
            "[services.api]\nsummary = \"The API.\"\n\
             [services.gone]\nsummary = \"Removed.\"\n\
             [databases.magentos]\nsummary = \"The control plane's database.\"\n\
             [databases.old]\nsummary = \"Dropped.\"\n",
        );
        let subjects = |kind: &str| -> Vec<&str> {
            warnings
                .iter()
                .filter(|w| w.kind == kind)
                .map(|w| w.subject.as_str())
                .collect()
        };
        assert!(!subjects("missing-annotation").contains(&"service:api"));
        assert!(subjects("missing-annotation").contains(&"service:worker"));
        assert!(subjects("missing-annotation").contains(&"database:magentos_identity"));
        assert!(!subjects("missing-annotation").contains(&"database:magentos"));
        assert_eq!(
            subjects("stale-annotation"),
            ["service:gone", "database:old"]
        );
    }

    #[test]
    fn reads_the_real_compose_file_and_dockerfile() {
        let root = crate::workspace_root();
        let workspace = super::super::crates::load(&root).expect("cargo metadata runs");
        let binaries: BTreeSet<&str> = workspace
            .packages
            .iter()
            .flat_map(|package| package.binaries.iter().map(String::as_str))
            .collect();
        let (compose, warnings) = load(&root, &binaries).expect("compose.yaml reads");
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut model = Model::new();
        let binary_crates = workspace
            .packages
            .iter()
            .flat_map(|package| {
                package
                    .binaries
                    .iter()
                    .map(|b| (b.clone(), package.name.clone()))
            })
            .collect();
        add(
            &mut model,
            &compose,
            &binary_crates,
            &Annotations::default(),
        );
        for service in ["postgres", "nats", "api", "identity", "analytics", "worker"] {
            node(&model, &format!("service:{service}"));
        }
        assert!(edge(&model, "service:api", "crate:magentos-api", "built-from").is_some());
        assert!(
            edge(
                &model,
                "service:identity",
                "database:magentos_identity",
                "database"
            )
            .is_some()
        );
        assert!(edge(&model, "service:api", "service:identity", "http").is_some());
    }
}
