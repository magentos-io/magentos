//! The prose of the explorer, which no extractor can derive: what each part is
//! for. It lives in `docs/architecture/annotations.toml`.
//!
//! A part without a note, a note without a part, and a link to a missing
//! document become warnings in the explorer. They never fail a build: the code
//! changes faster than the prose, and a visible gap is better than a blocked
//! branch.

use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path};

use serde::Deserialize;

use super::model::Warning;

/// Where the notes are, relative to the workspace root.
pub const PATH: &str = "docs/architecture/annotations.toml";

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Annotations {
    /// By layer folder name: `core`, `server`, `identity`, `analytics`, `front-ends`.
    pub layers: BTreeMap<String, Note>,
    /// By package name.
    pub crates: BTreeMap<String, Note>,
    /// By Compose service name.
    pub services: BTreeMap<String, Note>,
    /// By database name.
    pub databases: BTreeMap<String, Note>,
    /// By event aggregate: `task`, `attempt`, `analytics.alert`, ...
    pub events: BTreeMap<String, Note>,
    /// By API resource: the first segment of the path, such as `tasks`.
    pub api: BTreeMap<String, Note>,
    /// The services that publish events to the stream.
    pub publishers: Vec<Publisher>,
    /// The durable consumers of the stream.
    pub consumers: Vec<Consumer>,
}

/// A service that puts events on the stream. Checked against the source: the
/// crate must still mention JetStream.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    /// The Compose service that runs it.
    pub service: String,
    #[serde(rename = "crate")]
    pub krate: String,
    pub summary: String,
    pub doc: Option<String>,
}

/// A durable consumer of the stream. The durable name and every subject are
/// checked against the source, so a change of either shows as a warning.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Consumer {
    /// The Compose service that runs it.
    pub service: String,
    #[serde(rename = "crate")]
    pub krate: String,
    pub durable: String,
    /// NATS subject filters: `*` is one token, `>` the rest.
    pub subjects: Vec<String>,
    pub summary: String,
    pub doc: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub summary: String,
    /// A document in the repository, relative to the workspace root.
    pub doc: Option<String>,
}

impl Annotations {
    /// Reads the notes. A missing or broken file gives no notes and a warning,
    /// so that the explorer still draws what it can.
    pub fn load(root: &Path) -> (Self, Vec<Warning>) {
        let path = root.join(PATH);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return (
                    Self::default(),
                    vec![Warning::new(
                        "annotations",
                        PATH,
                        "the annotations file does not exist, so nothing is explained",
                    )],
                );
            }
            Err(error) => {
                return (
                    Self::default(),
                    vec![Warning::new(
                        "annotations",
                        PATH,
                        format!("cannot read: {error}"),
                    )],
                );
            }
        };
        match toml::from_str(&text) {
            Ok(notes) => (notes, Vec::new()),
            Err(error) => (
                Self::default(),
                vec![Warning::new(
                    "annotations",
                    PATH,
                    format!("cannot parse: {error}"),
                )],
            ),
        }
    }

    /// Warnings for the links to documents that do not exist.
    pub fn broken_links(&self, root: &Path) -> Vec<Warning> {
        let sections = [
            ("layer", &self.layers),
            ("crate", &self.crates),
            ("service", &self.services),
            ("database", &self.databases),
            ("events", &self.events),
            ("api", &self.api),
        ];
        sections
            .into_iter()
            .flat_map(|(kind, notes)| {
                notes.iter().filter_map(move |(name, note)| {
                    let doc = note.doc.as_deref()?;
                    (!root.join(doc).is_file()).then(|| {
                        Warning::new(
                            "broken-doc-link",
                            format!("{kind}:{name}"),
                            format!("the note links {doc}, which does not exist"),
                        )
                    })
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_notes_and_rejects_unknown_fields() {
        let ok: Annotations = toml::from_str(
            "[crates.magentos-api]\nsummary = \"The REST API.\"\ndoc = \"docs/API.md\"\n",
        )
        .unwrap();
        assert_eq!(ok.crates["magentos-api"].summary, "The REST API.");
        assert!(toml::from_str::<Annotations>("[crates.x]\nsummery = \"typo\"\n").is_err());
        assert!(toml::from_str::<Annotations>("[unknown.x]\nsummary = \"s\"\n").is_err());
    }

    #[test]
    fn a_missing_file_warns_and_gives_no_notes() {
        let (notes, warnings) = Annotations::load(Path::new("/nonexistent-magentos-root"));
        assert!(notes.crates.is_empty());
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, "annotations");
    }

    #[test]
    fn a_link_to_a_missing_document_warns() {
        let notes: Annotations =
            toml::from_str("[crates.a]\nsummary = \"s\"\ndoc = \"docs/NOPE-does-not-exist.md\"\n")
                .unwrap();
        let warnings = notes.broken_links(Path::new(env!("CARGO_MANIFEST_DIR")));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].subject, "crate:a");
    }
}
