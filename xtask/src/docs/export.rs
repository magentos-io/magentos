//! A view as a Mermaid or a Graphviz diagram, to paste into a pull request or
//! a document. Only views drawn as lanes have edges worth exporting.

use std::{collections::BTreeMap, fmt::Write};

use super::model::{Layout, Model, Node, View};

/// How a diagram is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Mermaid,
    Dot,
}

impl Format {
    /// `mmd` or `dot`, as the file extension and the URL name them.
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "mmd" => Some(Self::Mermaid),
            "dot" => Some(Self::Dot),
            _ => None,
        }
    }
}

/// Edges that are an order or a condition, not a call: drawn dashed.
fn is_soft(kind: &str) -> bool {
    matches!(kind, "optional" | "starts-after" | "build")
}

/// The diagram of view `view_id`, or `None` for a view with no such drawing.
pub fn diagram(model: &Model, view_id: &str, format: Format) -> Option<String> {
    let view = model.views.iter().find(|view| view.id == view_id)?;
    if !matches!(view.layout, Layout::Lanes) {
        return None;
    }
    let nodes: Vec<&Node> = model
        .nodes
        .iter()
        .filter(|node| node.view == view.id)
        .collect();
    let names: BTreeMap<&str, String> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.as_str(), format!("n{index}")))
        .collect();
    Some(match format {
        Format::Mermaid => mermaid(model, view, &nodes, &names),
        Format::Dot => dot(model, view, &nodes, &names),
    })
}

fn mermaid(model: &Model, view: &View, nodes: &[&Node], names: &BTreeMap<&str, String>) -> String {
    let quote = |text: &str| text.replace('"', "#quot;");
    let mut out = format!("%% {}\nflowchart TD\n", quote(&view.title));
    for (lane, group) in view.groups.iter().enumerate() {
        let members: Vec<&&Node> = nodes.iter().filter(|node| node.group == group.id).collect();
        if members.is_empty() {
            continue;
        }
        let _ = writeln!(out, "  subgraph g{lane}[\"{}\"]", quote(&group.label));
        for node in members {
            let _ = writeln!(
                out,
                "    {}[\"{}\"]",
                names[node.id.as_str()],
                quote(&node.label)
            );
        }
        out.push_str("  end\n");
    }
    for edge in model.edges.iter().filter(|edge| edge.view == view.id) {
        let (Some(from), Some(to)) = (names.get(edge.from.as_str()), names.get(edge.to.as_str()))
        else {
            continue;
        };
        let arrow = if is_soft(&edge.kind) { "-.->" } else { "-->" };
        let label = edge.label.as_deref().unwrap_or(&edge.kind);
        let _ = writeln!(out, "  {from} {arrow}|\"{}\"| {to}", quote(label));
    }
    out
}

fn dot(model: &Model, view: &View, nodes: &[&Node], names: &BTreeMap<&str, String>) -> String {
    let quote = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = format!(
        "digraph \"{}\" {{\n  rankdir=TB;\n  node [shape=box, fontname=\"Helvetica\"];\n",
        quote(&view.id)
    );
    for (lane, group) in view.groups.iter().enumerate() {
        let members: Vec<&&Node> = nodes.iter().filter(|node| node.group == group.id).collect();
        if members.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "  subgraph cluster_{lane} {{\n    label=\"{}\";",
            quote(&group.label)
        );
        for node in members {
            let _ = writeln!(
                out,
                "    {} [label=\"{}\"];",
                names[node.id.as_str()],
                quote(&node.label)
            );
        }
        out.push_str("  }\n");
    }
    for edge in model.edges.iter().filter(|edge| edge.view == view.id) {
        let (Some(from), Some(to)) = (names.get(edge.from.as_str()), names.get(edge.to.as_str()))
        else {
            continue;
        };
        let label = edge.label.as_deref().unwrap_or(&edge.kind);
        let style = if is_soft(&edge.kind) {
            ", style=dashed"
        } else {
            ""
        };
        let _ = writeln!(out, "  {from} -> {to} [label=\"{}\"{style}];", quote(label));
    }
    out.push_str("}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::super::model::{Edge, Group};
    use serde_json::Map;

    use super::*;

    fn node(id: &str, label: &str, group: &str, view: &str) -> Node {
        Node {
            id: id.to_owned(),
            kind: "crate".to_owned(),
            view: view.to_owned(),
            group: group.to_owned(),
            label: label.to_owned(),
            summary: None,
            doc: None,
            props: Map::new(),
        }
    }

    fn edge(from: &str, to: &str, kind: &str, label: Option<&str>, view: &str) -> Edge {
        Edge {
            from: from.to_owned(),
            to: to.to_owned(),
            kind: kind.to_owned(),
            view: view.to_owned(),
            label: label.map(str::to_owned),
        }
    }

    fn model() -> Model {
        let mut model = Model::new();
        model.views.push(View {
            id: "crates".to_owned(),
            title: "Crates".to_owned(),
            summary: String::new(),
            layout: Layout::Lanes,
            groups: vec![
                Group {
                    id: "top".to_owned(),
                    label: "Top \"lane\"".to_owned(),
                    summary: None,
                },
                Group {
                    id: "empty".to_owned(),
                    label: "Empty".to_owned(),
                    summary: None,
                },
                Group {
                    id: "low".to_owned(),
                    label: "Low".to_owned(),
                    summary: None,
                },
            ],
        });
        model.views.push(View {
            id: "api".to_owned(),
            title: "API".to_owned(),
            summary: String::new(),
            layout: Layout::List,
            groups: Vec::new(),
        });
        model
            .nodes
            .push(node("crate:a", "a \"quoted\"", "top", "crates"));
        model.nodes.push(node("crate:b", "b", "low", "crates"));
        model.nodes.push(node("route:/x", "/x", "x", "api"));
        model
            .edges
            .push(edge("crate:a", "crate:b", "depends", None, "crates"));
        model.edges.push(edge(
            "crate:a",
            "crate:b",
            "optional",
            Some("tui"),
            "crates",
        ));
        // Another view's edge and an edge to a node of another view are not drawn.
        model
            .edges
            .push(edge("crate:a", "route:/x", "depends", None, "crates"));
        model
            .edges
            .push(edge("crate:a", "crate:b", "depends", None, "api"));
        model
    }

    #[test]
    fn mermaid_groups_nodes_in_lanes_and_dashes_soft_edges() {
        let text = diagram(&model(), "crates", Format::Mermaid).unwrap();
        assert!(text.starts_with("%% Crates\nflowchart TD\n"));
        assert!(text.contains("subgraph g0[\"Top #quot;lane#quot;\"]"));
        assert!(text.contains("n0[\"a #quot;quoted#quot;\"]"));
        assert!(!text.contains("Empty"), "an empty lane is left out");
        assert!(text.contains("n0 -->|\"depends\"| n1"));
        assert!(text.contains("n0 -.->|\"tui\"| n1"));
        assert_eq!(
            text.matches("-->").count() + text.matches("-.->").count(),
            2
        );
    }

    #[test]
    fn dot_escapes_and_styles() {
        let text = diagram(&model(), "crates", Format::Dot).unwrap();
        assert!(text.starts_with("digraph \"crates\" {"));
        assert!(text.contains("label=\"Top \\\"lane\\\"\";"));
        assert!(text.contains("n0 -> n1 [label=\"depends\"];"));
        assert!(text.contains("n0 -> n1 [label=\"tui\", style=dashed];"));
        assert!(text.trim_end().ends_with('}'));
    }

    #[test]
    fn a_list_view_or_an_unknown_view_has_no_diagram() {
        assert!(diagram(&model(), "api", Format::Mermaid).is_none());
        assert!(diagram(&model(), "nope", Format::Dot).is_none());
    }

    #[test]
    fn formats_come_from_their_extension() {
        assert_eq!(Format::from_extension("mmd"), Some(Format::Mermaid));
        assert_eq!(Format::from_extension("dot"), Some(Format::Dot));
        assert_eq!(Format::from_extension("svg"), None);
    }
}
