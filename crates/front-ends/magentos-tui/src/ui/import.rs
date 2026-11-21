//! The open issues of a repository's tracker, to make tasks of.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Cell, Paragraph, Row, Table, TableState},
};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, ImportView},
    query::Query,
};

pub fn render(frame: &mut Frame, area: Rect, app: &App, view: &ImportView, theme: &Theme) {
    let query = Query::Issues(view.repository);
    let Some(issues) = app.store.issues(view.repository) else {
        let text = match app.store.error(&query) {
            Some(error) => Line::styled(format!("cannot read the issues: {error}"), theme.danger),
            None => Line::styled("asking the tracker for its open issues…", theme.dim),
        };
        frame.render_widget(
            Paragraph::new(text).block(Block::bordered().border_style(theme.dim)),
            area,
        );
        return;
    };
    let [about, list] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let git_ref = issues
        .head
        .git_ref
        .strip_prefix("refs/heads/")
        .unwrap_or(&issues.head.git_ref);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" a task made here starts from ", theme.dim),
            Span::raw(format!("{git_ref} @ {}", format::short(&issues.head.sha))),
            Span::styled(format!(" of {}", issues.head.target), theme.dim),
        ])),
        about,
    );

    let mut title = format!(" Open issues  {}", issues.issues.len());
    if issues.more {
        title.push_str(", newest first; the tracker has more");
    }
    if app.store.is_loading(&query) {
        title.push_str("  loading…");
    }
    let block = Block::bordered()
        .title(format!("{title} "))
        .border_style(theme.focus);
    if issues.issues.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled("no open issue", theme.dim)).block(block),
            list,
        );
        return;
    }
    let rows = issues.issues.iter().map(|issue| {
        let number = issue
            .external_id
            .rsplit_once('#')
            .map_or(issue.external_id.as_str(), |(_, number)| number);
        Row::new([
            Cell::from(Span::styled(format!("#{number}"), theme.accent)),
            Cell::from(issue.title.clone()),
            Cell::from(Span::styled(issue.labels.join(", "), theme.dim)),
            Cell::from(Span::styled(
                issue
                    .updated_at
                    .map(|at| format::ago(app.now, at))
                    .unwrap_or_default(),
                theme.dim,
            )),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(7),
            Constraint::Fill(3),
            Constraint::Fill(1),
            Constraint::Length(10),
        ],
    )
    .header(Row::new(["", "title", "labels", "updated"]).style(theme.dim))
    .row_highlight_style(theme.selected)
    .block(block);
    let selected = view
        .issues
        .index(issues.issues.iter().map(|issue| issue.external_id.clone()));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, list, &mut state);
}
