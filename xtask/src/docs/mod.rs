//! `cargo xtask docs`: the architecture of Magentos, extracted from the working
//! tree when asked for, so that it cannot be older than the code.
//!
//! Nothing here is committed output. The extractors turn what the code already
//! states (Cargo manifests, the architecture test) into a [`model::Model`];
//! `docs/architecture/annotations.toml` adds the prose no extractor can derive.

mod annotations;
mod api;
mod bundle;
mod crates;
mod events;
mod export;
mod fingerprint;
mod model;
mod runtime;
mod server;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use annotations::Annotations;
use export::Format;
use model::{Model, Warning};

/// The port `serve` listens on unless told otherwise.
const DEFAULT_PORT: u16 = 7878;

pub const USAGE: &str = "usage: cargo xtask docs <command>

  serve [--port N]    serve the architecture explorer on http://127.0.0.1:7878,
                      rebuilt from the working tree whenever a file it reads changes
  build [--out DIR]   write the explorer as one HTML file, the model, and the
                      diagrams, to target/architecture (nothing is committed)
  graph <view> [--dot]
                      print a view (crates, runtime, events) as a Mermaid
                      diagram, or as Graphviz with --dot
  model               print the model as JSON";

/// Runs `cargo xtask docs <args>`.
pub fn run(mut args: impl Iterator<Item = String>) -> ExitCode {
    let root = crate::workspace_root();
    let command = args.next();
    let rest: Vec<String> = args.collect();
    match (command.as_deref(), rest.as_slice()) {
        (Some("model"), []) => print_model(&root),
        (Some("serve"), []) => serve(&root, DEFAULT_PORT),
        (Some("serve"), [flag, port]) if flag == "--port" => match port.parse() {
            Ok(port) => serve(&root, port),
            Err(_) => usage(),
        },
        (Some("build"), []) => build(&root, &root.join("target").join("architecture")),
        (Some("build"), [flag, out]) if flag == "--out" => build(&root, &PathBuf::from(out)),
        (Some("graph"), [view]) => graph(&root, view, Format::Mermaid),
        (Some("graph"), [view, flag]) if flag == "--dot" => graph(&root, view, Format::Dot),
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn print_model(root: &Path) -> ExitCode {
    match serde_json::to_string_pretty(&build_model(root)) {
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

fn serve(root: &Path, port: u16) -> ExitCode {
    let listener = match server::bind(port) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("xtask: cannot listen on 127.0.0.1:{port}: {error}");
            return ExitCode::FAILURE;
        }
    };
    match listener.local_addr() {
        Ok(address) => println!(
            "xtask: the architecture explorer is on http://{address}\nxtask: it reads the working tree, so edit a file and the page follows; Ctrl-C stops it"
        ),
        Err(error) => eprintln!("xtask: cannot read the address: {error}"),
    }
    match server::run(&listener, root.to_path_buf()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: the server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}

fn build(root: &Path, out: &Path) -> ExitCode {
    let model = build_model(root);
    match bundle::build(root, out, &model) {
        Ok(files) => {
            println!("xtask: wrote {} to {}", files.join(", "), out.display());
            println!("xtask: open {}", out.join("index.html").display());
            if !model.warnings.is_empty() {
                println!(
                    "xtask: {} warnings, shown in the explorer",
                    model.warnings.len()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn graph(root: &Path, view: &str, format: Format) -> ExitCode {
    match export::diagram(&build_model(root), view, format) {
        Some(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!(
                "xtask: `{view}` is not a view drawn as a graph (try crates, runtime, events)"
            );
            ExitCode::from(2)
        }
    }
}

/// Extracts the whole model from the tree under `root`. An extractor that
/// fails leaves its view out and says why in `warnings`.
pub fn build_model(root: &Path) -> Model {
    let mut model = Model::new();
    // Taken first: a file saved during the extraction then shows as a change.
    model.fingerprint = fingerprint::of(root);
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
