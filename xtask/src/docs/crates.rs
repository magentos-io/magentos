//! The crate graph: every workspace crate, its layer, and the workspace crates
//! it depends on, as Cargo reports them.
//!
//! The layers come from [`crate::layers`], which the architecture test
//! enforces, so the picture cannot disagree with the rules it illustrates.

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::{Map, Value, json};

use super::{
    annotations::Annotations,
    model::{Edge, Group, Layout, Model, Node, Rule, View, Warning},
};
use crate::layers::LAYERS;

/// The id of the view, which edges, nodes, and rules name.
pub const VIEW: &str = "crates";

/// Lanes from the crates nothing depends on, at the top, to the ones everything
/// does, at the bottom.
const LANE_ORDER: [&str; 6] = [
    "front-ends",
    "server",
    "identity",
    "analytics",
    "core",
    "tooling",
];

/// The lane for a crate no layer lists. The architecture test fails on one.
const UNPLACED: &str = "unplaced";

#[derive(Debug)]
pub struct Workspace {
    pub root: PathBuf,
    pub packages: Vec<Package>,
}

#[derive(Debug)]
pub struct Package {
    pub name: String,
    pub manifest: PathBuf,
    /// Names of the binaries it builds.
    pub binaries: Vec<String>,
    /// Normal and build dependencies; a test may start the whole server, so
    /// dev-dependencies do not count.
    pub dependencies: Vec<Dependency>,
}

#[derive(Debug)]
pub struct Dependency {
    pub name: String,
    /// Only built with a feature.
    pub optional: bool,
    /// Only used by the build script.
    pub build: bool,
}

/// Asks Cargo for the workspace.
pub fn load(root: &Path) -> Result<Workspace, String> {
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let metadata = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("cannot read cargo metadata: {error}"))?;
    parse(&metadata)
}

/// Reads the output of `cargo metadata --no-deps`.
pub fn parse(metadata: &Value) -> Result<Workspace, String> {
    let root = metadata["workspace_root"]
        .as_str()
        .ok_or("cargo metadata has no workspace_root")?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?;
    let mut parsed = Vec::new();
    for package in packages {
        let name = package["name"]
            .as_str()
            .ok_or("a package has no name")?
            .to_owned();
        let manifest = package["manifest_path"]
            .as_str()
            .ok_or_else(|| format!("{name} has no manifest_path"))?;
        let binaries = package["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|target| {
                target["kind"]
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|kind| kind.as_str() == Some("bin")))
            })
            .filter_map(|target| target["name"].as_str().map(str::to_owned))
            .collect();
        // A dependency can be declared twice, for instance once per platform.
        let mut dependencies: BTreeMap<String, Dependency> = BTreeMap::new();
        for dependency in package["dependencies"].as_array().into_iter().flatten() {
            let kind = dependency["kind"].as_str();
            let Some(dependency_name) = dependency["name"].as_str() else {
                continue;
            };
            if kind == Some("dev") {
                continue;
            }
            let optional = dependency["optional"].as_bool().unwrap_or(false);
            let build = kind == Some("build");
            dependencies
                .entry(dependency_name.to_owned())
                .and_modify(|seen| {
                    seen.optional &= optional;
                    seen.build &= build;
                })
                .or_insert(Dependency {
                    name: dependency_name.to_owned(),
                    optional,
                    build,
                });
        }
        parsed.push(Package {
            name,
            manifest: PathBuf::from(manifest),
            binaries,
            dependencies: dependencies.into_values().collect(),
        });
    }
    Ok(Workspace {
        root: PathBuf::from(root),
        packages: parsed,
    })
}

/// The layer folder name of a crate, from the lists the architecture test holds.
fn layer_of(name: &str) -> Option<&'static str> {
    LAYERS
        .iter()
        .find(|(_, crates)| crates.contains(&name))
        .map(|(folder, _)| {
            Path::new(folder)
                .file_name()
                .and_then(OsStr::to_str)
                .unwrap_or("tooling")
        })
}

/// `front-ends` becomes `Front ends`.
fn lane_label(layer: &str) -> String {
    let mut label = layer.replace('-', " ");
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    label
}

/// The path of a file from the workspace root, with `/` on every platform.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Adds the crates view to `model`, and says what it could not explain.
pub fn add(model: &mut Model, workspace: &Workspace, notes: &Annotations) -> Vec<Warning> {
    let mut warnings = Vec::new();
    let names: BTreeSet<&str> = workspace
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();

    let mut groups: Vec<Group> = LANE_ORDER
        .iter()
        .map(|layer| Group {
            id: (*layer).to_owned(),
            label: lane_label(layer),
            summary: notes.layers.get(*layer).map(|note| note.summary.clone()),
        })
        .collect();

    for package in &workspace.packages {
        let layer = layer_of(&package.name);
        if layer.is_none() {
            warnings.push(Warning::new(
                "no-layer",
                format!("crate:{}", package.name),
                "no layer lists this crate (xtask/src/layers.rs)",
            ));
        }
        let note = notes.crates.get(&package.name);
        if note.is_none() {
            warnings.push(Warning::new(
                "missing-annotation",
                format!("crate:{}", package.name),
                format!(
                    "{PATH} has no [crates.{}]",
                    package.name,
                    PATH = super::annotations::PATH
                ),
            ));
        }
        let external: Vec<&str> = package
            .dependencies
            .iter()
            .map(|dependency| dependency.name.as_str())
            .filter(|name| !names.contains(name))
            .collect();
        let mut props = Map::new();
        props.insert("layer".to_owned(), json!(layer.unwrap_or(UNPLACED)));
        props.insert(
            "path".to_owned(),
            json!(relative(
                &workspace.root,
                package.manifest.parent().unwrap_or(&package.manifest)
            )),
        );
        props.insert("binaries".to_owned(), json!(package.binaries));
        props.insert("external_dependencies".to_owned(), json!(external));
        model.nodes.push(Node {
            id: format!("crate:{}", package.name),
            kind: "crate".to_owned(),
            view: VIEW.to_owned(),
            group: layer.unwrap_or(UNPLACED).to_owned(),
            label: package.name.clone(),
            summary: note.map(|note| note.summary.clone()),
            doc: note.and_then(|note| note.doc.clone()),
            props,
        });
        for dependency in &package.dependencies {
            if !names.contains(dependency.name.as_str()) {
                continue;
            }
            let kind = if dependency.optional {
                "optional"
            } else if dependency.build {
                "build"
            } else {
                "depends"
            };
            model.edges.push(Edge {
                from: format!("crate:{}", package.name),
                to: format!("crate:{}", dependency.name),
                kind: kind.to_owned(),
                view: VIEW.to_owned(),
                label: None,
            });
        }
    }

    if model.nodes.iter().any(|node| node.group == UNPLACED) {
        groups.push(Group {
            id: UNPLACED.to_owned(),
            label: "Unplaced".to_owned(),
            summary: Some("Crates no layer lists.".to_owned()),
        });
    }
    for name in notes
        .crates
        .keys()
        .filter(|name| !names.contains(name.as_str()))
    {
        warnings.push(Warning::new(
            "stale-annotation",
            format!("crate:{name}"),
            "the note describes a crate that is not in the workspace",
        ));
    }
    for layer in notes
        .layers
        .keys()
        .filter(|layer| !LANE_ORDER.contains(&layer.as_str()))
    {
        warnings.push(Warning::new(
            "stale-annotation",
            format!("layer:{layer}"),
            "the note describes a layer the explorer does not know",
        ));
    }

    model.views.push(View {
        id: VIEW.to_owned(),
        title: "Crates".to_owned(),
        summary: "Workspace crates by layer, with the dependencies Cargo reports. An edge points at the crate depended on.".to_owned(),
        layout: Layout::Lanes,
        groups,
    });
    warnings
}

/// The rules the architecture test holds, from the names of its tests.
pub fn rules(test_source: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut after_test_attribute = false;
    for line in test_source.lines().map(str::trim) {
        if line == "#[test]" {
            after_test_attribute = true;
        } else if let Some(rest) = line.strip_prefix("fn ") {
            if after_test_attribute {
                let name = rest.split('(').next().unwrap_or_default().trim();
                rules.push(Rule {
                    id: name.to_owned(),
                    view: VIEW.to_owned(),
                    text: sentence(name),
                });
            }
            after_test_attribute = false;
        } else if !line.starts_with("#[") && !line.starts_with("//") {
            after_test_attribute = false;
        }
    }
    rules
}

/// `front_ends_never_touch_the_database` becomes `Front ends never touch the database.`
fn sentence(name: &str) -> String {
    let mut text = name.replace('_', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text.push('.');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({
            "workspace_root": "/w",
            "packages": [
                {
                    "name": "magentos-api",
                    "manifest_path": "/w/crates/server/magentos-api/Cargo.toml",
                    "targets": [
                        {"name": "magentos_api", "kind": ["lib"]},
                        {"name": "magentos-api", "kind": ["bin"]}
                    ],
                    "dependencies": [
                        {"name": "magentos-contracts", "kind": null, "optional": false},
                        {"name": "magentos-storage", "kind": null, "optional": false},
                        {"name": "magentos-storage", "kind": "dev", "optional": false},
                        {"name": "axum", "kind": null, "optional": false},
                        {"name": "rust-embed", "kind": null, "optional": true},
                        {"name": "wiremock", "kind": "dev", "optional": false}
                    ]
                },
                {
                    "name": "magentos-storage",
                    "manifest_path": "/w/crates/server/magentos-storage/Cargo.toml",
                    "targets": [{"name": "magentos_storage", "kind": ["lib"]}],
                    "dependencies": [
                        {"name": "magentos-contracts", "kind": null, "optional": true},
                        {"name": "magentos-contracts", "kind": null, "optional": false},
                        {"name": "sqlx", "kind": null, "optional": false}
                    ]
                },
                {
                    "name": "magentos-contracts",
                    "manifest_path": "/w/crates/core/magentos-contracts/Cargo.toml",
                    "targets": [{"name": "magentos_contracts", "kind": ["lib"]}],
                    "dependencies": []
                },
                {
                    "name": "mystery",
                    "manifest_path": "/w/crates/other/mystery/Cargo.toml",
                    "targets": [],
                    "dependencies": [{"name": "magentos-contracts", "kind": "build", "optional": false}]
                }
            ]
        })
    }

    fn model_of(notes: &str) -> (Model, Vec<Warning>) {
        let workspace = parse(&fixture()).unwrap();
        let notes: Annotations = toml::from_str(notes).unwrap();
        let mut model = Model::new();
        let warnings = add(&mut model, &workspace, &notes);
        (model, warnings)
    }

    fn edge<'a>(model: &'a Model, from: &str, to: &str) -> Option<&'a Edge> {
        model
            .edges
            .iter()
            .find(|edge| edge.from == format!("crate:{from}") && edge.to == format!("crate:{to}"))
    }

    #[test]
    fn places_crates_in_the_layers_the_architecture_test_holds() {
        let (model, _) = model_of("");
        let group = |name: &str| {
            model
                .nodes
                .iter()
                .find(|node| node.id == format!("crate:{name}"))
                .map(|node| node.group.clone())
        };
        assert_eq!(group("magentos-api").as_deref(), Some("server"));
        assert_eq!(group("magentos-contracts").as_deref(), Some("core"));
        assert_eq!(group("mystery").as_deref(), Some("unplaced"));
        let lanes: Vec<_> = model.views[0]
            .groups
            .iter()
            .map(|g| g.id.as_str())
            .collect();
        assert_eq!(lanes.first(), Some(&"front-ends"));
        assert_eq!(lanes.last(), Some(&"unplaced"));
    }

    #[test]
    fn draws_workspace_dependencies_only_and_never_dev_ones() {
        let (model, _) = model_of("");
        assert_eq!(
            edge(&model, "magentos-api", "magentos-storage")
                .unwrap()
                .kind,
            "depends"
        );
        assert!(edge(&model, "magentos-api", "magentos-contracts").is_some());
        assert_eq!(
            model
                .edges
                .iter()
                .filter(|e| e.from == "crate:magentos-api")
                .count(),
            2
        );
        assert_eq!(
            edge(&model, "mystery", "magentos-contracts").unwrap().kind,
            "build"
        );
    }

    #[test]
    fn a_dependency_declared_twice_is_optional_only_if_every_declaration_is() {
        let (model, _) = model_of("");
        assert_eq!(
            edge(&model, "magentos-storage", "magentos-contracts")
                .unwrap()
                .kind,
            "depends"
        );
    }

    #[test]
    fn lists_external_dependencies_and_binaries_as_facts() {
        let (model, _) = model_of("");
        let api = model
            .nodes
            .iter()
            .find(|n| n.id == "crate:magentos-api")
            .unwrap();
        assert_eq!(
            api.props["external_dependencies"],
            json!(["axum", "rust-embed"])
        );
        assert_eq!(api.props["binaries"], json!(["magentos-api"]));
        assert_eq!(api.props["path"], json!("crates/server/magentos-api"));
    }

    #[test]
    fn explains_what_it_can_and_warns_about_the_rest() {
        let (model, warnings) = model_of(
            "[crates.magentos-api]\nsummary = \"The REST API.\"\n\
             [crates.gone]\nsummary = \"Removed.\"\n\
             [layers.server]\nsummary = \"The control plane.\"\n\
             [layers.nowhere]\nsummary = \"Not a layer.\"\n",
        );
        let api = model
            .nodes
            .iter()
            .find(|n| n.id == "crate:magentos-api")
            .unwrap();
        assert_eq!(api.summary.as_deref(), Some("The REST API."));
        let kinds = |kind: &str| -> Vec<&str> {
            warnings
                .iter()
                .filter(|w| w.kind == kind)
                .map(|w| w.subject.as_str())
                .collect()
        };
        assert_eq!(
            kinds("missing-annotation"),
            [
                "crate:magentos-storage",
                "crate:magentos-contracts",
                "crate:mystery"
            ]
        );
        assert_eq!(kinds("stale-annotation"), ["crate:gone", "layer:nowhere"]);
        assert_eq!(kinds("no-layer"), ["crate:mystery"]);
        let server = model.views[0]
            .groups
            .iter()
            .find(|g| g.id == "server")
            .unwrap();
        assert_eq!(server.summary.as_deref(), Some("The control plane."));
    }

    #[test]
    fn rules_come_from_the_test_names() {
        let source = "\
/// Docs.\n#[test]\nfn front_ends_never_touch_the_database() {\n}\n\
fn helper() {}\n\
#[test]\n#[ignore = \"slow\"]\nfn nothing_depends_on_the_api() {}\n\
#[test]\nconst X: u8 = 1;\nfn not_a_test() {}\n";
        let rules = rules(source);
        let ids: Vec<_> = rules.iter().map(|rule| rule.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "front_ends_never_touch_the_database",
                "nothing_depends_on_the_api"
            ]
        );
        assert_eq!(rules[0].text, "Front ends never touch the database.");
    }

    #[test]
    fn reads_the_real_workspace() {
        let root = crate::workspace_root();
        let workspace = load(&root).expect("cargo metadata runs");
        let mut model = Model::new();
        let (notes, mut warnings) = Annotations::load(&root);
        warnings.extend(add(&mut model, &workspace, &notes));
        assert!(
            warnings
                .iter()
                .all(|w| w.kind != "no-layer" && w.kind != "annotations"),
            "{warnings:?}"
        );
        assert!(model.nodes.len() >= 18);
        for edge in &model.edges {
            assert!(
                model.has_node(&edge.from) && model.has_node(&edge.to),
                "{edge:?}"
            );
        }
        let architecture =
            std::fs::read_to_string(root.join("xtask/tests/architecture.rs")).unwrap();
        assert!(rules(&architecture).len() >= 10);
    }
}
