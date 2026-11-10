//! One change: what it proposes, and how its state moved.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Paragraph, TableState},
};

use magentos_contracts::ChangeResponse;

use super::{format, task::history_table, theme::Theme};
use crate::core::{
    app::{App, ChangeView},
    query::Query,
};

pub fn render(frame: &mut Frame, area: Rect, app: &App, view: &ChangeView, theme: &Theme) {
    let [detail, list] = Layout::vertical([Constraint::Length(9), Constraint::Fill(1)]).areas(area);
    match app.change(view) {
        Some(change) => details(frame, detail, app, change, theme),
        None => {
            let text = match app.store.error(Query::Changes(view.task)) {
                Some(error) => Line::styled(error.to_string(), theme.danger),
                None if app.store.is_loading(Query::Changes(view.task)) => {
                    Line::styled("loading…", theme.dim)
                }
                None => Line::styled("this change is gone", theme.dim),
            };
            frame.render_widget(Paragraph::new(text).block(Block::bordered()), detail);
        }
    }
    let entries = app.change_history(view);
    let table = history_table(app, &entries, theme).block(
        Block::bordered()
            .title(format!(" History {} ", entries.len()))
            .border_style(theme.focus),
    );
    let selected = view.history.index(entries.iter().map(|entry| entry.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, list, &mut state);
}

fn details(frame: &mut Frame, area: Rect, app: &App, change: &ChangeResponse, theme: &Theme) {
    let label = |text: &'static str| Span::styled(format!("{text:<11}"), theme.dim);
    let task = app
        .store
        .listed_task(change.task_id)
        .map_or_else(String::new, |item| item.task.title.clone());
    let compare = app
        .store
        .task(change.task_id)
        .and_then(|task| {
            compare_url(
                &task.repository.git_remote_url,
                &change.base_sha,
                &change.result_sha,
            )
        })
        .map_or_else(|| Span::styled("—", theme.dim), Span::raw);
    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!("Change {}", format::short(&change.id.0.to_string())),
                theme.accent,
            ),
            Span::raw("  "),
            Span::styled(change.status.clone(), theme.status(&change.status)),
            Span::styled(format!("  of {task}"), theme.dim),
        ]),
        Line::from(vec![label("id"), Span::raw(change.id.0.to_string())]),
        Line::from(vec![label("branch"), Span::raw(change.branch.clone())]),
        Line::from(vec![label("base"), Span::raw(change.base_sha.clone())]),
        Line::from(vec![label("result"), Span::raw(change.result_sha.clone())]),
        Line::from(vec![
            label("proposed"),
            Span::raw(format!(
                "by {} · epoch {} · {}",
                format::short(&change.proposed_by.0.to_string()),
                change.lease_epoch,
                format::ago(app.now, change.created_at)
            )),
        ]),
        Line::from(vec![label("compare"), compare]),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().border_style(theme.dim)),
        area,
    );
}

/// A link to the diff on the Git host, for hosts whose URLs are known.
fn compare_url(remote: &str, base: &str, result: &str) -> Option<String> {
    let path = remote.strip_prefix("https://github.com/")?;
    let repository = path.trim_end_matches('/').trim_end_matches(".git");
    (!repository.is_empty())
        .then(|| format!("https://github.com/{repository}/compare/{base}...{result}"))
}

#[cfg(test)]
mod tests {
    use super::compare_url;

    #[test]
    fn a_github_remote_links_to_the_diff_and_another_host_does_not() {
        assert_eq!(
            compare_url("https://github.com/acme/app.git", "a1", "b2").as_deref(),
            Some("https://github.com/acme/app/compare/a1...b2")
        );
        assert_eq!(
            compare_url("https://github.com/acme/app", "a1", "b2").as_deref(),
            Some("https://github.com/acme/app/compare/a1...b2")
        );
        assert_eq!(compare_url("git@github.com:acme/app.git", "a1", "b2"), None);
        assert_eq!(compare_url("https://gitlab.com/acme/app", "a1", "b2"), None);
    }
}
