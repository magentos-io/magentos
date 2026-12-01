//! The crate layering AGENTS.md describes, checked against Cargo's view of
//! the workspace so that a new dependency cannot quietly break it.
//!
//! Only normal and build dependencies count: a test may start the whole
//! server, as the MCP end-to-end tests do.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

/// Every workspace crate, by layer. A new crate must be placed here, and in
/// its layer's folder (see `LAYERS`).
const FRONT_ENDS: [&str; 7] = [
    "magentos-cli",
    "magentos-client",
    "magentos-mcp",
    "magentos-ops",
    "magentos-runner",
    "magentos-shell",
    "magentos-tui",
];
const CORE: [&str; 2] = ["magentos-contracts", "magentos-domain"];
const SERVER: [&str; 4] = [
    "magentos-api",
    "magentos-providers",
    "magentos-storage",
    "magentos-worker",
];
/// The identity service, which owns its own database, and the library every
/// other service uses to trust the tokens it issues.
const IDENTITY: [&str; 2] = ["magentos-auth-token", "magentos-identity"];
/// The analytics service, which owns its own database and learns from events
/// (docs/adr/0001), and the client other services call it with.
const ANALYTICS: [&str; 2] = ["magentos-analytics", "magentos-analytics-client"];
const TOOLING: [&str; 1] = ["xtask"];

/// Each layer with the folder, relative to the workspace root, that holds its
/// crates, each in a folder named after its package, so the tree shows the
/// layering these tests hold.
const LAYERS: [(&str, &[&str]); 6] = [
    ("crates/front-ends", &FRONT_ENDS),
    ("crates/core", &CORE),
    ("crates/server", &SERVER),
    ("crates/identity", &IDENTITY),
    ("crates/analytics", &ANALYTICS),
    ("", &TOOLING),
];

/// Crates that do I/O. The core is pure: contracts and domain rules run
/// anywhere, front ends included.
const IO: [&str; 5] = ["axum", "hyper", "reqwest", "sqlx", "tokio"];

struct Workspace {
    /// The folder of the root Cargo.toml.
    root: PathBuf,
    /// Crate name to its normal and build dependencies.
    dependencies: BTreeMap<String, Vec<String>>,
    /// Crate name to its manifest path.
    manifests: BTreeMap<String, PathBuf>,
}

impl Workspace {
    fn load() -> Self {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let output = Command::new(cargo)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo metadata runs");
        assert!(
            output.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut dependencies = BTreeMap::new();
        let mut manifests = BTreeMap::new();
        for package in metadata["packages"].as_array().unwrap() {
            let name = package["name"].as_str().unwrap().to_owned();
            let names = package["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|dependency| dependency["kind"].as_str() != Some("dev"))
                .map(|dependency| dependency["name"].as_str().unwrap().to_owned())
                .collect();
            manifests.insert(
                name.clone(),
                PathBuf::from(package["manifest_path"].as_str().unwrap()),
            );
            dependencies.insert(name, names);
        }
        Self {
            root: PathBuf::from(metadata["workspace_root"].as_str().unwrap()),
            dependencies,
            manifests,
        }
    }

    /// Every `(crate, dependency)` pair among `crates` that uses one of `forbidden`.
    fn violations(&self, crates: &[&str], forbidden: &[&str]) -> Vec<String> {
        crates
            .iter()
            .flat_map(|name| {
                self.dependencies[*name]
                    .iter()
                    .filter(|dependency| forbidden.contains(&dependency.as_str()))
                    .map(move |dependency| format!("{name} -> {dependency}"))
            })
            .collect()
    }
}

#[test]
fn every_crate_has_a_layer() {
    let workspace = Workspace::load();
    let unplaced: Vec<&String> = workspace
        .dependencies
        .keys()
        .filter(|name| {
            !LAYERS
                .iter()
                .any(|(_, layer)| layer.contains(&name.as_str()))
        })
        .collect();
    assert!(
        unplaced.is_empty(),
        "place {unplaced:?} in a layer of xtask/tests/architecture.rs: \
         a front end (talks to the REST API only), the core (pure contracts and \
         rules), the server (owns the database), identity or analytics (each \
         owns its own)"
    );
}

#[test]
fn every_crate_lives_in_its_layer_folder() {
    let workspace = Workspace::load();
    let misplaced: Vec<String> = LAYERS
        .iter()
        .flat_map(|(folder, layer)| layer.iter().map(move |name| Path::new(folder).join(name)))
        .filter(|expected| {
            let name = expected.file_name().unwrap().to_str().unwrap();
            workspace.manifests[name] != workspace.root.join(expected).join("Cargo.toml")
        })
        .map(|expected| expected.display().to_string())
        .collect();
    assert!(
        misplaced.is_empty(),
        "move each crate to the folder of its layer, named after its package, \
         so that the tree shows the layering: {misplaced:?}"
    );
}

#[test]
fn workspace_crates_are_declared_once() {
    let workspace = Workspace::load();
    let local: Vec<&String> = workspace
        .manifests
        .iter()
        .filter(|(_, manifest)| {
            std::fs::read_to_string(manifest)
                .unwrap()
                .contains("path = \"../")
        })
        .map(|(name, _)| name)
        .collect();
    assert!(
        local.is_empty(),
        "take workspace crates with `<crate>.workspace = true`: their folders \
         are written once, in [workspace.dependencies] of the root Cargo.toml. \
         Fix {local:?}"
    );
}

#[test]
fn front_ends_never_touch_the_database() {
    let violations = Workspace::load().violations(
        &FRONT_ENDS,
        &[
            "sqlx",
            "magentos-api",
            "magentos-providers",
            "magentos-storage",
            "magentos-worker",
        ],
    );
    assert!(
        violations.is_empty(),
        "front ends call the REST API through magentos-client and never reach \
         the database or the server crates: {violations:?}"
    );
}

#[test]
fn the_core_does_no_io() {
    let workspace = Workspace::load();
    let mut violations = workspace.violations(&CORE, &IO);
    violations.extend(workspace.violations(&CORE, &FRONT_ENDS));
    violations.extend(workspace.violations(&CORE, &SERVER));
    violations.extend(workspace.violations(&["magentos-contracts"], &["magentos-domain"]));
    assert!(
        violations.is_empty(),
        "contracts and domain rules stay pure so every crate can use them; put \
         persistence in magentos-storage and HTTP in magentos-api or \
         magentos-client. Contracts depend on nothing in the workspace: \
         {violations:?}"
    );
}

#[test]
fn only_the_server_owns_the_database() {
    let workspace = Workspace::load();
    let owners = [
        "magentos-api",
        "magentos-analytics",
        "magentos-identity",
        "magentos-storage",
        "magentos-worker",
    ];
    let others: Vec<&str> = workspace
        .dependencies
        .keys()
        .map(String::as_str)
        .filter(|name| !owners.contains(name))
        .collect();
    let violations = workspace.violations(&others, &["sqlx"]);
    assert!(
        violations.is_empty(),
        "SQL lives in magentos-storage (the API and the worker only open the \
         pool and run migrations), or in the identity and analytics services \
         for their own databases: {violations:?}"
    );
}

#[test]
fn storage_knows_nothing_of_http_or_the_worker() {
    let violations = Workspace::load().violations(
        &["magentos-storage"],
        &["axum", "magentos-api", "magentos-worker"],
    );
    assert!(
        violations.is_empty(),
        "storage is called by the API and the worker, never the reverse: {violations:?}"
    );
}

#[test]
fn nothing_depends_on_the_api() {
    let workspace = Workspace::load();
    let all: Vec<&str> = workspace.dependencies.keys().map(String::as_str).collect();
    let violations = workspace.violations(&all, &["magentos-api"]);
    assert!(
        violations.is_empty(),
        "magentos-api is the top of the server; share code through contracts, \
         domain, or storage instead: {violations:?}"
    );
}

#[test]
fn the_identity_service_keeps_to_its_own_database() {
    let violations = Workspace::load().violations(
        &["magentos-identity"],
        &[
            "magentos-api",
            "magentos-providers",
            "magentos-storage",
            "magentos-worker",
        ],
    );
    assert!(
        violations.is_empty(),
        "magentos-identity owns the magentos_identity database and learns about \
         the control plane from events only: {violations:?}"
    );
}

#[test]
fn the_analytics_service_keeps_to_its_own_database() {
    let workspace = Workspace::load();
    let mut violations = workspace.violations(&ANALYTICS, &SERVER);
    violations.extend(workspace.violations(&ANALYTICS, &FRONT_ENDS));
    violations.extend(workspace.violations(&ANALYTICS, &["magentos-identity"]));
    assert!(
        violations.is_empty(),
        "magentos-analytics owns the magentos_analytics database and learns \
         about the others from events only: {violations:?}"
    );
}

#[test]
fn nothing_depends_on_the_analytics_service() {
    let workspace = Workspace::load();
    let all: Vec<&str> = workspace.dependencies.keys().map(String::as_str).collect();
    let violations = workspace.violations(&all, &["magentos-analytics"]);
    assert!(
        violations.is_empty(),
        "other services reach analytics over HTTP, with \
         magentos-analytics-client, and work without it: {violations:?}"
    );
}

#[test]
fn calling_analytics_needs_no_database() {
    let workspace = Workspace::load();
    let client = ["magentos-analytics-client"];
    let mut violations = workspace.violations(&client, &["sqlx", "magentos-analytics"]);
    violations.extend(workspace.violations(&client, &SERVER));
    violations.extend(workspace.violations(&client, &FRONT_ENDS));
    violations.extend(workspace.violations(&client, &IDENTITY));
    assert!(
        violations.is_empty(),
        "magentos-analytics-client speaks HTTP with the contracts only, so any \
         service may call analytics: {violations:?}"
    );
}

#[test]
fn trusting_a_token_needs_no_database() {
    let workspace = Workspace::load();
    let mut violations = workspace.violations(&["magentos-auth-token"], &["sqlx"]);
    violations.extend(workspace.violations(&["magentos-auth-token"], &SERVER));
    violations.extend(workspace.violations(&["magentos-auth-token"], &FRONT_ENDS));
    violations.extend(workspace.violations(&["magentos-auth-token"], &["magentos-identity"]));
    assert!(
        violations.is_empty(),
        "every service verifies access tokens with magentos-auth-token, front \
         ends included, so it depends on contracts alone: {violations:?}"
    );
}

#[test]
fn nothing_depends_on_the_identity_service() {
    let workspace = Workspace::load();
    let all: Vec<&str> = workspace.dependencies.keys().map(String::as_str).collect();
    let violations = workspace.violations(&all, &["magentos-identity"]);
    assert!(
        violations.is_empty(),
        "services reach the identity service over HTTP and events, and share \
         token checks through magentos-auth-token: {violations:?}"
    );
}

#[test]
fn every_crate_inherits_the_workspace_lints() {
    let workspace = Workspace::load();
    let missing: Vec<&String> = workspace
        .manifests
        .iter()
        .filter(|(_, manifest)| {
            let text = std::fs::read_to_string(manifest).unwrap();
            !text.contains("[lints]\nworkspace = true")
                && !text.contains("[lints]\r\nworkspace = true")
        })
        .map(|(name, _)| name)
        .collect();
    assert!(
        missing.is_empty(),
        "add `[lints]\\nworkspace = true` to the Cargo.toml of {missing:?}"
    );
}
