//! One change under review: what it proposes, where its integration stands,
//! the diff, and how its state moved.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::{Block, Paragraph, TableState},
};

use magentos_contracts::{ChangeIntegrationResponse, ChangeResponse};

use super::{format, task::history_table, theme::Theme};
use crate::core::{
    app::{App, ChangeFocus, ChangeView},
    diff::{self, LineKind},
    query::Query,
};

/// Width below which the checks go under the diff instead of beside it.
const SIDE_BY_SIDE: u16 = 110;

pub fn render(frame: &mut Frame, area: Rect, app: &App, view: &ChangeView, theme: &Theme) {
    if view.wide {
        diff_pane(frame, area, app, view, theme);
        return;
    }
    let [detail, body, list] = Layout::vertical([
        Constraint::Length(7),
        Constraint::Fill(1),
        Constraint::Length(8),
    ])
    .areas(area);
    match app.change(view) {
        Some(change) => details(frame, detail, app, view, change, theme),
        None => {
            let text = match app.store.error(&Query::Changes(view.task)) {
                Some(error) => Line::styled(error.to_string(), theme.danger),
                None if app.store.is_loading(&Query::Changes(view.task)) => {
                    Line::styled("loading…", theme.dim)
                }
                None => Line::styled("this change is gone", theme.dim),
            };
            frame.render_widget(Paragraph::new(text).block(Block::bordered()), detail);
        }
    }
    let (diff_area, evidence_area) = if body.width >= SIDE_BY_SIDE {
        let [left, right] =
            Layout::horizontal([Constraint::Fill(3), Constraint::Fill(2)]).areas(body);
        (left, right)
    } else {
        let [top, bottom] =
            Layout::vertical([Constraint::Fill(2), Constraint::Fill(1)]).areas(body);
        (top, bottom)
    };
    diff_pane(frame, diff_area, app, view, theme);
    evidence(frame, evidence_area, app, view, theme);

    let entries = app.change_history(view);
    let focused = view.focus == ChangeFocus::History;
    let table = history_table(app, &entries, theme).block(
        Block::bordered()
            .title(format!(" History {} ", entries.len()))
            .border_style(if focused { theme.focus } else { theme.dim }),
    );
    let selected = view.history.index(entries.iter().map(|entry| entry.id));
    let mut state = TableState::default().with_selected(focused.then_some(selected));
    frame.render_stateful_widget(table, list, &mut state);
}

fn details(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    view: &ChangeView,
    change: &ChangeResponse,
    theme: &Theme,
) {
    let label = |text: &'static str| Span::styled(format!("{text:<11}"), theme.dim);
    let task = app
        .listed_task(change.task_id)
        .map(|item| item.task.title.clone())
        .or_else(|| {
            app.store
                .task(change.task_id)
                .map(|task| task.task.title.clone())
        })
        .unwrap_or_default();
    let integration = app.store.integration(view.id);
    let status = integration.map_or(change.status.as_str(), |integration| {
        integration.status.as_str()
    });
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                format!("Change {}", format::short(&change.id.0.to_string())),
                theme.accent,
            ),
            Span::raw("  "),
            Span::styled(status.to_owned(), theme.status(status)),
            Span::styled(format!("  of {task}"), theme.dim),
        ]),
        Line::from(vec![
            label("commits"),
            Span::raw(format!(
                "{} → {}",
                format::short(&change.base_sha),
                format::short(&change.result_sha)
            )),
            Span::styled(format!(" on {}", change.branch), theme.dim),
            Span::styled(
                format!(
                    " · by {} under epoch {} · {}",
                    app.agent_name(change.proposed_by),
                    change.lease_epoch,
                    format::ago(app.now, change.created_at)
                ),
                theme.dim,
            ),
        ]),
    ];
    match integration {
        Some(integration) => lines.extend(standing(integration, theme)),
        None => lines.push(Line::from(vec![
            label("integration"),
            match app.store.error(&Query::Integration(view.id)) {
                Some(error) => Span::styled(error.to_string(), theme.danger),
                None => Span::styled("loading…", theme.dim),
            },
        ])),
    }
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().border_style(theme.dim)),
        area,
    );
}

/// The pull request, the policy, and how the change ended, if it did.
fn standing(integration: &ChangeIntegrationResponse, theme: &Theme) -> Vec<Line<'static>> {
    let label = |text: &'static str| Span::styled(format!("{text:<11}"), theme.dim);
    let approvals = integration
        .reviews
        .iter()
        .filter(|review| review.verdict == "approved")
        .count();
    let pull = match &integration.pull_request {
        Some(pull) => Line::from(vec![
            label("pull"),
            Span::raw(format!("#{} into {}", pull.number, pull.target_branch)),
            Span::styled(format!("  {}", pull.url), theme.dim),
        ]),
        None => Line::from(vec![
            label("pull"),
            Span::styled("not opened yet: the worker opens it", theme.dim),
        ]),
    };
    let enough = approvals as u32 >= integration.required_approvals;
    let mut lines = vec![
        pull,
        Line::from(vec![
            label("policy"),
            Span::styled(
                format!(
                    "{approvals} of {} approvals",
                    integration.required_approvals
                ),
                if enough { theme.ok } else { theme.warn },
            ),
            Span::styled(
                format!(
                    " · checks must pass · merges by {} at the result",
                    integration.merge_method
                ),
                theme.dim,
            ),
        ]),
    ];
    if let Some(merge_sha) = &integration.merge_sha {
        lines.push(Line::from(vec![
            label("merged"),
            Span::styled(format!("as {}", format::short(merge_sha)), theme.ok),
        ]));
    } else if let Some(outcome) = &integration.outcome {
        lines.push(Line::from(vec![
            label("outcome"),
            Span::styled(outcome.clone(), theme.danger),
        ]));
    }
    lines
}

fn diff_pane(frame: &mut Frame, area: Rect, app: &App, view: &ChangeView, theme: &Theme) {
    let focused = view.focus == ChangeFocus::Diff;
    let block = Block::bordered().border_style(if focused { theme.focus } else { theme.dim });
    let Some(diff) = app.store.diff(view.id) else {
        let text = match app.store.error(&Query::Diff(view.id)) {
            Some(error) => Line::styled(format!("no diff: {error}"), theme.danger),
            None => Line::styled("asking the Git host for the diff…", theme.dim),
        };
        frame.render_widget(Paragraph::new(text).block(block.title(" Diff ")), area);
        return;
    };
    let lines = diff::lines(diff);
    let (additions, deletions) = diff.files.iter().fold((0, 0), |(added, removed), file| {
        (added + file.additions, removed + file.deletions)
    });
    let file = lines
        .get(view.scroll)
        .map_or(0, |line| line.file + 1)
        .min(diff.files.len());
    let title = format!(
        " Diff  {} commit{} · {} file{} +{additions} −{deletions} · file {file}/{} ",
        diff.commits.len(),
        if diff.commits.len() == 1 { "" } else { "s" },
        diff.files.len(),
        if diff.files.len() == 1 { "" } else { "s" },
        diff.files.len(),
    );
    let shown: Vec<Line> = lines
        .iter()
        .skip(view.scroll)
        .take(area.height.saturating_sub(2) as usize)
        .map(|line| {
            let style = match line.kind {
                LineKind::File => theme.accent.add_modifier(Modifier::BOLD),
                LineKind::Hunk => theme.dim,
                LineKind::Added => theme.ok,
                LineKind::Removed => theme.danger,
                LineKind::Context => theme.text,
                LineKind::Note => theme.warn,
            };
            let text = if line.kind == LineKind::File {
                format!("▸ {}", line.text)
            } else {
                line.text.clone()
            };
            Line::styled(text, style)
        })
        .collect();
    frame.render_widget(Paragraph::new(shown).block(block.title(title)), area);
}

/// The checks observed on the result, and the verdicts given.
fn evidence(frame: &mut Frame, area: Rect, app: &App, view: &ChangeView, theme: &Theme) {
    let mut lines = Vec::new();
    match app.store.integration(view.id) {
        Some(integration) if integration.checks.is_empty() => {
            lines.push(Line::styled("no check has reported yet", theme.dim));
        }
        Some(integration) => {
            for check in &integration.checks {
                let (mark, style) = match (check.status.as_str(), check.conclusion.as_deref()) {
                    ("completed", Some("success" | "neutral" | "skipped")) => ("✓", theme.ok),
                    ("completed", _) => ("✗", theme.danger),
                    _ => ("◷", theme.warn),
                };
                let state = check
                    .conclusion
                    .clone()
                    .unwrap_or_else(|| check.status.replace('_', " "));
                lines.push(Line::from(vec![
                    Span::styled(format!("{mark} "), style),
                    Span::raw(check.name.clone()),
                    Span::styled(format!("  {state}"), style),
                    Span::styled(
                        check
                            .app_slug
                            .as_ref()
                            .map(|slug| format!("  {slug}"))
                            .unwrap_or_default(),
                        theme.dim,
                    ),
                ]));
            }
        }
        None => lines.push(Line::styled("loading…", theme.dim)),
    }
    if let Some(integration) = app.store.integration(view.id)
        && !integration.reviews.is_empty()
    {
        lines.push(Line::raw(""));
        for review in &integration.reviews {
            let style = if review.verdict == "approved" {
                theme.ok
            } else {
                theme.danger
            };
            let by = review.user_id.map_or_else(
                || "the operator".to_owned(),
                |user| format::short(&user.0.to_string()).to_owned(),
            );
            lines.push(Line::from(vec![
                Span::styled(review.verdict.clone(), style),
                Span::styled(
                    format!(" by {by} {}", format::ago(app.now, review.created_at)),
                    theme.dim,
                ),
            ]));
            if let Some(note) = &review.note {
                lines.push(Line::raw(format!("  {note}")));
            }
        }
    }
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .title(" Checks and reviews ")
                .border_style(theme.dim),
        ),
        area,
    );
}
