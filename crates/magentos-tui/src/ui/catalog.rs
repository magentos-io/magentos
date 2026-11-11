//! The catalog as one tree: organisations with their groups, connections,
//! and projects; projects with their repositories, agents, and connections;
//! and users with what they own.

use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use super::theme::Theme;
use crate::core::{
    app::{App, Home, Pane},
    catalog::Node,
    query::Query,
};

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let focused = home.pane == Pane::Catalog;
    let Some(catalog) = app.store.catalog() else {
        let text = match app.store.error(&Query::Catalog) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(
            Paragraph::new(text).block(super::home::pane("Catalog".to_owned(), focused, theme)),
            area,
        );
        return;
    };
    let mut title = format!(
        "Catalog  {} organisations · {} users · {} projects · {} repositories",
        catalog.organizations.len(),
        catalog.users.len(),
        catalog.projects.len(),
        catalog.repositories.len()
    );
    if app.store.is_loading(&Query::Catalog) {
        title.push_str("  loading…");
    }
    let block = super::home::pane(title, focused, theme).title_bottom(Line::styled(
        " connections are made with magentos connections create, for their credentials ",
        theme.dim,
    ));
    let rows = app.catalog_rows();
    if rows.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                "nothing yet; n creates an organisation or a user",
                theme.dim,
            ))
            .block(block),
            area,
        );
        return;
    }
    let selected = home.catalog.index(rows.iter().map(|row| row.node));
    let table = Table::new(
        rows.iter().map(|row| {
            let (glyph, style) = look(row.node, theme);
            Row::new([
                Cell::from(Line::from(vec![
                    Span::raw("  ".repeat(row.depth)),
                    Span::styled(format!("{glyph} "), style),
                    Span::styled(row.name.clone(), name_style(row.node, theme)),
                ])),
                Cell::from(Span::styled(row.detail.clone(), theme.dim)),
            ])
        }),
        [Constraint::Fill(1), Constraint::Fill(1)],
    )
    .row_highlight_style(if focused { theme.selected } else { theme.text })
    .block(block);
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// The mark of a row's kind.
fn look(node: Node, theme: &Theme) -> (&'static str, Style) {
    match node {
        Node::Organization(_) => ("■", theme.accent),
        Node::User(_) => ("●", theme.accent),
        Node::Group(_) => ("○", theme.dim),
        Node::Project(_) => ("▸", theme.ok),
        Node::Repository(_) => ("⎇", theme.text),
        Node::Connection(_) => ("⇄", theme.dim),
        Node::Agents(_) => ("@", theme.dim),
    }
}

fn name_style(node: Node, theme: &Theme) -> Style {
    match node {
        Node::Organization(_) | Node::User(_) | Node::Project(_) => {
            theme.text.add_modifier(Modifier::BOLD)
        }
        _ => theme.text,
    }
}
