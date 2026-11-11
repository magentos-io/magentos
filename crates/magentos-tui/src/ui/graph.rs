//! The dependency graph: each task under the depth of its longest chain of
//! prerequisites, with what it waits on and how many wait on it.

use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    graph,
    query::Query,
};

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let query = Query::Dependencies(app.scope);
    let focused = home.pane == Pane::Graph;
    let Some(dependencies) = app.store.dependencies(app.scope) else {
        let text = match app.store.error(&query) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(
            Paragraph::new(text).block(super::home::pane("Graph".to_owned(), focused, theme)),
            area,
        );
        return;
    };
    let nodes = graph::nodes(dependencies);
    let waiting = nodes.iter().filter(|node| !node.free()).count();
    let mut title = format!(
        "Graph  {} tasks · {} dependencies · {waiting} waiting",
        nodes.len(),
        dependencies.dependencies.len()
    );
    if app.store.is_loading(&query) {
        title.push_str("  loading…");
    }
    let block = super::home::pane(title, focused, theme).title_bottom(Line::styled(
        " :depend <id> makes the selected task wait ",
        theme.dim,
    ));
    if nodes.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                "no task waits on another; select one and :depend <id prefix>",
                theme.dim,
            ))
            .block(block),
            area,
        );
        return;
    }
    let rows = nodes.iter().map(|node| {
        let indent = if node.depth == 0 {
            String::new()
        } else {
            format!("{}└ ", "  ".repeat(node.depth - 1))
        };
        let waits = if node.waits_on.is_empty() {
            Span::styled("—", theme.dim)
        } else if node.free() {
            Span::styled("✓ prerequisites completed", theme.ok)
        } else {
            let open: Vec<String> = node
                .waits_on
                .iter()
                .filter(|prerequisite| prerequisite.status != "completed")
                .map(|prerequisite| prerequisite.title.clone())
                .collect();
            Span::styled(format!("◷ {}", open.join(", ")), theme.warn)
        };
        Row::new([
            Cell::from(Span::styled(
                node.task.status.clone(),
                theme.status(&node.task.status),
            )),
            Cell::from(Span::styled(
                format::short(&node.task.id.0.to_string()).to_owned(),
                theme.dim,
            )),
            Cell::from(Line::from(vec![
                Span::styled(indent, theme.dim),
                Span::raw(node.task.title.clone()),
            ])),
            Cell::from(waits),
            Cell::from(Span::styled(
                if node.blocks == 0 {
                    String::new()
                } else {
                    format!("{} wait", node.blocks)
                },
                theme.dim,
            )),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(10),
            Constraint::Length(9),
            Constraint::Fill(2),
            Constraint::Fill(2),
            Constraint::Length(8),
        ],
    )
    .header(Row::new(["STATUS", "TASK", "TITLE", "WAITS ON", "BLOCKS"]).style(theme.dim))
    .row_highlight_style(if focused { theme.selected } else { theme.text })
    .block(block);
    let selected = home.graph.index(nodes.iter().map(|node| node.task.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}
