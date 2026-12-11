//! `cargo xtask docs`: the architecture of Magentos, extracted from the working
//! tree when asked for, so that it cannot be older than the code.
//!
//! Nothing here is committed output. The extractors turn what the code already
//! states (Cargo manifests, the architecture test) into a [`model::Model`];
//! `docs/architecture/annotations.toml` adds the prose no extractor can derive.

mod annotations;
mod crates;
mod model;

use std::{fs, path::Path, process::ExitCode};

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

    match crates::load(root) {
        Ok(workspace) => warnings.extend(crates::add(&mut model, &workspace, &notes)),
        Err(error) => warnings.push(Warning::new("extractor", "crates", error)),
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
