//! The versioned documents a scope holds: duty matrices, flows, limits,
//! blueprints, feature briefs, and preferences, with where each stands.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
};

use magentos_contracts::{DocumentResponse, DocumentStatus};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    query::Query,
};

/// Narrower than this, the content goes under the list.
const SIDE_BY_SIDE: u16 = 110;
/// Rows the limits panel takes, borders included.
const LIMITS_ROWS: u16 = 5;
/// Rows the content takes under the list, borders included.
const DETAIL_ROWS: u16 = 14;

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let focused = home.pane == Pane::Documents;
    let (limits, area) = match app.scope.repository {
        Some(repository) => {
            let [top, rest] =
                Layout::vertical([Constraint::Length(LIMITS_ROWS), Constraint::Fill(1)])
                    .areas(area);
            (Some((top, repository)), rest)
        }
        None => (None, area),
    };
    if let Some((top, repository)) = limits {
        limits_panel(frame, top, app, repository, theme);
    }
    let scope = app.document_scope();
    let query = Query::Documents(scope);
    let documents = app.store.documents(scope);
    let mut title = format!(
        "Documents  {}  at {}",
        documents.len(),
        scope.scope.as_str()
    );
    if app.store.is_loading(&query) {
        title.push_str("  loading…");
    }
    let block = super::home::pane(title, focused, theme).title_bottom(Line::styled(
        " narrow the scope with p to see a project's or repository's own ",
        theme.dim,
    ));
    if documents.is_empty() {
        let text = match app.store.error(&query) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None if app.store.is_loading(&query) => Line::styled("loading…", theme.dim),
            None => Line::styled(
                "no document here; a scope holds only what was saved at it",
                theme.dim,
            ),
        };
        frame.render_widget(
            Paragraph::new(text).wrap(Wrap { trim: true }).block(block),
            area,
        );
        return;
    }
    let (list, detail) = if area.width >= SIDE_BY_SIDE {
        let [list, detail] =
            Layout::horizontal([Constraint::Fill(3), Constraint::Fill(2)]).areas(area);
        (list, detail)
    } else {
        let [list, detail] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(DETAIL_ROWS)]).areas(area);
        (list, detail)
    };
    let selected = home
        .documents
        .index(documents.iter().map(|document| document.key.clone()));
    let table = Table::new(
        documents.iter().map(|document| {
            Row::new([
                Cell::from(Span::styled(document.key.kind.as_str(), theme.dim)),
                Cell::from(Span::styled(document.key.name.clone(), theme.text)),
                Cell::from(Span::styled(format!("r{}", document.revision), theme.dim)),
                Cell::from(Span::styled(
                    status(document.status),
                    status_style(document, theme),
                )),
                Cell::from(Span::styled(
                    if document.enforced { "locked" } else { "" },
                    theme.warn,
                )),
            ])
        }),
        [
            Constraint::Length(14),
            Constraint::Fill(1),
            Constraint::Length(5),
            Constraint::Length(9),
            Constraint::Length(7),
        ],
    )
    .row_highlight_style(if focused { theme.selected } else { theme.text })
    .block(block);
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, list, &mut state);
    if let Some(document) = documents.get(selected) {
        details(frame, detail, app, document, theme);
    }
}

fn details(frame: &mut Frame, area: Rect, app: &App, document: &DocumentResponse, theme: &Theme) {
    let field = |label: &str, value: String, style: Style| {
        Line::from(vec![
            Span::styled(format!("{label:<9}"), theme.dim),
            Span::styled(value, style),
        ])
    };
    let mut lines = vec![
        field(
            "status",
            status(document.status).to_owned(),
            status_style(document, theme),
        ),
        field("revision", document.revision.to_string(), theme.text),
        field(
            "locked",
            if document.enforced {
                "yes: the scopes below may only narrow it".to_owned()
            } else {
                "no".to_owned()
            },
            theme.text,
        ),
    ];
    if let Some(at) = document.updated_at {
        lines.push(field("saved", format::ago(app.now, at), theme.text));
    }
    lines.push(field("hash", document.content_hash.clone(), theme.dim));
    lines.push(Line::raw(""));
    let content = serde_json::to_string_pretty(&document.document)
        .unwrap_or_else(|_| document.document.to_string());
    lines.extend(
        content
            .lines()
            .map(|line| Line::styled(line.to_owned(), theme.text)),
    );
    frame.render_widget(
        Paragraph::new(lines).block(super::home::pane(
            format!("{} {}", document.key.kind.as_str(), document.key.name),
            false,
            theme,
        )),
        area,
    );
}

fn status(status: DocumentStatus) -> &'static str {
    status.as_str()
}

fn status_style(document: &DocumentResponse, theme: &Theme) -> Style {
    match document.status {
        DocumentStatus::Approved => theme.ok,
        DocumentStatus::Draft => theme.warn,
    }
}

/// The limits in force at the repository in scope, with the revision of the
/// narrowest document that set them.
fn limits_panel(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    repository: magentos_contracts::RepositoryId,
    theme: &Theme,
) {
    let query = Query::Limits(repository);
    let (title, body) = match app.store.limits(repository) {
        Some(limits) => (
            if limits.revision == 0 {
                "Limits in force  built-in".to_owned()
            } else {
                format!("Limits in force  revision {}", limits.revision)
            },
            Line::styled(limits.limits.to_string(), theme.text),
        ),
        None => (
            "Limits in force".to_owned(),
            match app.store.error(&query) {
                Some(error) => Line::styled(error.to_string(), theme.danger),
                None => Line::styled("loading…", theme.dim),
            },
        ),
    };
    frame.render_widget(
        Paragraph::new(body)
            .wrap(Wrap { trim: true })
            .block(super::home::pane(title, false, theme)),
        area,
    );
}
