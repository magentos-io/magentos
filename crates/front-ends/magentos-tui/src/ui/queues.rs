//! The integration queues: each repository's open changes, by how far their
//! integration got, under the repository's policy.

use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Modifier, Style},
    text::Span,
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use magentos_contracts::{ChangeIntegrationResponse, ChangeResponse, RepositoryResponse};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    query::Query,
};

/// Where a change waits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    /// The worker has yet to open its pull request.
    Opening,
    /// Its checks are running.
    Checks,
    /// It passed and waits on approvals.
    Approval,
    /// It has what it needs; the worker merges it.
    Merging,
}

impl Stage {
    pub fn of(change: &ChangeResponse, integration: Option<&ChangeIntegrationResponse>) -> Self {
        let status = integration.map_or(change.status.as_str(), |integration| {
            integration.status.as_str()
        });
        match status {
            "proposed" => Self::Opening,
            "validated"
                if integration.is_some_and(|integration| {
                    approvals(integration) < integration.required_approvals
                }) =>
            {
                Self::Approval
            }
            "validated" => Self::Merging,
            _ => Self::Checks,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Checks => "checks",
            Self::Approval => "your approval",
            Self::Merging => "merging",
        }
    }

    fn style(self, theme: &Theme) -> Style {
        match self {
            Self::Opening => theme.dim,
            Self::Checks => theme.accent,
            Self::Approval => theme.warn,
            Self::Merging => theme.ok,
        }
    }
}

fn approvals(integration: &ChangeIntegrationResponse) -> u32 {
    integration
        .reviews
        .iter()
        .filter(|review| review.verdict == "approved")
        .count() as u32
}

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let query = Query::Queues(app.scope);
    let queues = app.store.queues(app.scope);
    let open = queues
        .iter()
        .map(|queue| queue.changes.len())
        .sum::<usize>();
    let mut title = format!("Integration queues  {open} open");
    if app.store.is_loading(&query) {
        title.push_str("  loading…");
    }
    let focused = home.pane == Pane::Queues;
    let mut block = super::home::pane(title, focused, theme);
    if let Some(error) = app.store.error(&query) {
        block = block.title_bottom(ratatui::text::Line::styled(
            format!(" {error} "),
            theme.danger,
        ));
    }
    if queues.is_empty() {
        let text = if app.store.is_loading(&query) {
            "loading…"
        } else {
            "no repository in scope"
        };
        frame.render_widget(
            Paragraph::new(Span::styled(text, theme.dim)).block(block),
            area,
        );
        return;
    }

    let mut rows = Vec::new();
    let mut change_rows = Vec::new();
    for queue in queues {
        rows.push(heading(app, &queue.repository, &queue.changes, theme));
        for change in &queue.changes {
            change_rows.push(rows.len());
            rows.push(change_row(app, change, theme));
        }
    }
    let table = Table::new(
        rows,
        [
            Constraint::Length(14),
            Constraint::Length(9),
            Constraint::Fill(2),
            Constraint::Length(14),
            Constraint::Fill(1),
            Constraint::Length(10),
        ],
    )
    .header(Row::new(["STAGE", "CHANGE", "TASK", "AGENT", "STANDING", "WAITING"]).style(theme.dim))
    .row_highlight_style(if focused { theme.selected } else { theme.text })
    .block(block);
    let changes = app.queued_changes();
    let selected = home.queues.index(changes.iter().map(|change| change.id));
    let mut state = TableState::default().with_selected(change_rows.get(selected).copied());
    frame.render_stateful_widget(table, area, &mut state);
}

/// A repository's name, policy, and how many of its changes wait where.
fn heading(
    app: &App,
    repository: &RepositoryResponse,
    changes: &[ChangeResponse],
    theme: &Theme,
) -> Row<'static> {
    let mut counts = [0usize; 4];
    for change in changes {
        let stage = Stage::of(change, app.store.integration(change.id));
        counts[stage as usize] += 1;
    }
    let summary = if changes.is_empty() {
        "nothing open".to_owned()
    } else {
        [
            Stage::Opening,
            Stage::Checks,
            Stage::Approval,
            Stage::Merging,
        ]
        .into_iter()
        .filter(|stage| counts[*stage as usize] > 0)
        .map(|stage| format!("{} {}", counts[stage as usize], stage.label()))
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let branch = repository
        .default_ref
        .strip_prefix("refs/heads/")
        .unwrap_or(&repository.default_ref);
    let policy = format!(
        "into {branch} · {} approval{} · {}",
        repository.required_approvals,
        if repository.required_approvals == 1 {
            ""
        } else {
            "s"
        },
        repository.merge_method
    );
    Row::new([
        Cell::from(Span::styled(
            format!("▸ {}", repository.name),
            theme.accent.add_modifier(Modifier::BOLD),
        )),
        Cell::from(""),
        Cell::from(Span::styled(policy, theme.dim)),
        Cell::from(""),
        Cell::from(Span::styled(summary, theme.dim)),
        Cell::from(""),
    ])
}

fn change_row(app: &App, change: &ChangeResponse, theme: &Theme) -> Row<'static> {
    let integration = app.store.integration(change.id);
    let stage = Stage::of(change, integration);
    let title = app
        .listed_task(change.task_id)
        .map(|item| item.task.title.clone())
        .unwrap_or_default();
    let standing = match (stage, integration) {
        (_, None) => String::new(),
        (Stage::Opening, Some(_)) => "the worker opens the pull request".to_owned(),
        (Stage::Checks, Some(integration)) => {
            let passed = integration
                .checks
                .iter()
                .filter(|check| {
                    matches!(
                        check.conclusion.as_deref(),
                        Some("success" | "neutral" | "skipped")
                    )
                })
                .count();
            format!("{passed} of {} checks passed", integration.checks.len())
        }
        (Stage::Approval | Stage::Merging, Some(integration)) => format!(
            "{} of {} approvals{}",
            approvals(integration),
            integration.required_approvals,
            integration
                .pull_request
                .as_ref()
                .map(|pull| format!(" · #{}", pull.number))
                .unwrap_or_default()
        ),
    };
    Row::new([
        Cell::from(Span::styled(
            format!("  {}", stage.label()),
            stage.style(theme),
        )),
        Cell::from(Span::styled(
            format::short(&change.id.0.to_string()).to_owned(),
            theme.dim,
        )),
        Cell::from(title),
        Cell::from(app.agent_name(change.proposed_by)),
        Cell::from(standing),
        Cell::from(Span::styled(
            format::ago(app.now, change.created_at),
            theme.dim,
        )),
    ])
}
