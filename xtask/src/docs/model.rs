//! The architecture model: a plain graph that every view of the explorer is
//! drawn from.
//!
//! The viewer knows nothing about crates, services, or events. It draws
//! `nodes` in the `groups` of a view and `edges` between them, so a new view
//! is a new extractor and an entry in `views`, with no change to the viewer.

use serde::Serialize;
use serde_json::{Map, Value};

/// The shape of the model; the viewer refuses a newer one.
pub const MODEL_VERSION: u32 = 1;

#[derive(Debug, Default, Serialize)]
pub struct Model {
    pub version: u32,
    /// Changes whenever a file the model is read from changes; the viewer
    /// polls it to know when to ask again.
    pub fingerprint: String,
    pub views: Vec<View>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Constraints the codebase holds, shown beside the view they belong to.
    pub rules: Vec<Rule>,
    /// What the extractors could not explain or could not find.
    pub warnings: Vec<Warning>,
}

/// One diagram of the explorer.
#[derive(Debug, Serialize)]
pub struct View {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub layout: Layout,
    /// The lanes (or columns) of the view, in drawing order. A node sits in
    /// the group named by its `group`.
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// Horizontal lanes, one per group, top to bottom.
    Lanes,
    /// One section per group, each a list of cards with no edges.
    List,
}

#[derive(Debug, Serialize)]
pub struct Group {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Node {
    /// Unique across the model, as `<kind>:<name>`.
    pub id: String,
    pub kind: String,
    pub view: String,
    pub group: String,
    pub label: String,
    /// What it is, from `annotations.toml`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// A document in the repository that explains it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// Facts the extractor found, shown in the info panel.
    pub props: Map<String, Value>,
}

#[derive(Debug, Serialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub view: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Rule {
    pub id: String,
    pub view: String,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Warning {
    pub kind: String,
    pub subject: String,
    pub message: String,
}

impl Warning {
    pub fn new(kind: &str, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            subject: subject.into(),
            message: message.into(),
        }
    }
}

impl Model {
    pub fn new() -> Self {
        Self {
            version: MODEL_VERSION,
            ..Self::default()
        }
    }

    /// Whether a node with this id exists.
    #[cfg(test)]
    pub fn has_node(&self, id: &str) -> bool {
        self.nodes.iter().any(|node| node.id == id)
    }
}
