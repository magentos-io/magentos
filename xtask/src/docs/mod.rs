//! `cargo xtask docs`: the architecture of Magentos, extracted from the working
//! tree when asked for, so that it cannot be older than the code.
//!
//! Nothing here is committed output. The extractors turn what the code already
//! states (Cargo manifests, the architecture test) into a [`model::Model`];
//! `docs/architecture/annotations.toml` adds the prose no extractor can derive.

mod annotations;
mod api;
mod crates;
mod events;
mod model;
mod runtime;

use std::{collections::BTreeMap, fs, path::Path, process::ExitCode};

use annotations::Annotations;
use model::{Model, Warning};

pub const USAGE: &str = "usage: cargo xtask docs model

  model  print the architecture model, as JSON, extracted from the working tree";

/// Runs `cargo xtask docs <args>`.
pub fn run(mut args: impl Iterator<Item = String>) -> ExitCode {
    match args.next().as_deref() {
        Some("model") if args.next().is_none() => {
            let model = build_model(&crate::workspace_root());
            match serde_json::to_string_pretty(&model) {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("xtask: cannot write the model: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Extracts the whole model from the tree under `root`. An extractor that
/// fails leaves its view out and says why in `warnings`.
pub fn build_model(root: &Path) -> Model {
    let mut model = Model::new();
    let (notes, mut warnings) = Annotations::load(root);
    warnings.extend(notes.broken_links(root));

    // The binaries each crate builds, which the runtime view needs to say what
    // an image runs.
    let mut binary_crates = BTreeMap::new();
    match crates::load(root) {
        Ok(workspace) => {
            for package in &workspace.packages {
                for binary in &package.binaries {
                    binary_crates.insert(binary.clone(), package.name.clone());
                }
            }
            warnings.extend(crates::add(&mut model, &workspace, &notes));
        }
        Err(error) => warnings.push(Warning::new("extractor", "crates", error)),
    }
    let binaries = binary_crates.keys().map(String::as_str).collect();
    match runtime::load(root, &binaries) {
        Ok((compose, found)) => {
            warnings.extend(found);
            warnings.extend(runtime::add(&mut model, &compose, &binary_crates, &notes));
        }
        Err(error) => warnings.push(Warning::new("extractor", "runtime", error)),
    }
    match events::read_sources(root) {
        Ok(sources) => {
            let schemas = events::schema_names(root);
            warnings.extend(events::add(&mut model, &sources, &schemas, &notes));
        }
        Err(error) => warnings.push(Warning::new("extractor", "events", error)),
    }
    match api::load(root) {
        Ok((routes, operations)) => {
            warnings.extend(api::add(&mut model, &routes, &operations, &notes));
        }
        Err(error) => warnings.push(Warning::new("extractor", "api", error)),
    }
    match fs::read_to_string(root.join("xtask").join("tests").join("architecture.rs")) {
        Ok(source) => model.rules.extend(crates::rules(&source)),
        Err(error) => warnings.push(Warning::new(
            "extractor",
            "rules",
            format!("cannot read the architecture test: {error}"),
        )),
    }

    model.warnings = warnings;
    model
}
