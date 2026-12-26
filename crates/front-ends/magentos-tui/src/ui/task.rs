//! One task: what it asks, its chain, lease, changes and why each stopped,
//! and its history.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Cell, Paragraph, Row, Table, TableState},
};

use magentos_contracts::{
    ActorKind, AgentId, ChangeLogEntry, FlowRunStatus, TaskAttemptResponse, TaskDetailResponse,
};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Tab, TaskView},
    query::Query,
};

pub fn render(frame: &mut Frame, area: Rect, app: &App, view: &TaskView, theme: &Theme) {
    let [detail, lists] =
        Layout::vertical([Constraint::Length(11), Constraint::Fill(1)]).areas(area);
    match app.store.task(view.id) {
        Some(task) => details(frame, detail, app, task, theme),
        None => {
            let text = match app.store.error(&Query::Task(view.id)) {
                Some(error) => Line::styled(error.to_string(), theme.danger),
                None => Line::styled("loading…", theme.dim),
            };
            frame.render_widget(Paragraph::new(text).block(Block::bordered()), detail);
        }
    }
    match view.tab {
        Tab::Changes => changes(frame, lists, app, view, theme),
        Tab::History => history(frame, lists, app, view, theme),
        Tab::Flow => flow(frame, lists, app, view, theme),
    }
}

fn details(frame: &mut Frame, area: Rect, app: &App, detail: &TaskDetailResponse, theme: &Theme) {
    let task = &detail.task;
    let label = |text: &'static str| Span::styled(format!("{text:<11}"), theme.dim);
    let lease = match &detail.lease {
        Some(lease) => {
            let (text, live) = format::lease(app.now, lease.expires_at);
            // What the holder declared at the claim, not what it runs on now.
            let profile = format::profile(
                lease.holder_harness.as_deref(),
                lease.holder_model.as_deref(),
            )
            .map(|profile| format!(" ({profile})"))
            .unwrap_or_default();
            Line::from(vec![
                label("lease"),
                Span::raw(format!(
                    "{}{profile} · epoch {} · ",
                    app.agent_name(lease.holder_id),
                    lease.epoch
                )),
                Span::styled(text, if live { theme.ok } else { theme.danger }),
            ])
        }
        None => Line::from(vec![label("lease"), Span::styled("none", theme.dim)]),
    };
    let link = match &detail.external_link {
        Some(link) => format!(
            "{} {}{}",
            link.provider,
            link.external_id,
            link.url
                .as_deref()
                .map(|url| format!("  {url}"))
                .unwrap_or_default()
        ),
        None => "none".to_owned(),
    };
    let tags = app.store.tags(task.id);
    let tags = if tags.is_empty() {
        Span::styled("none", theme.dim)
    } else {
        let shown: Vec<String> = tags
            .iter()
            .map(|tag| match tag.value.as_str() {
                "" => tag.key.as_str().to_owned(),
                value => format!("{}={value}", tag.key.as_str()),
            })
            .collect();
        Span::styled(shown.join("  "), theme.accent)
    };
    let lines = vec![
        Line::from(vec![
            Span::styled(task.title.clone(), theme.accent),
            Span::raw("  "),
            Span::styled(task.status.clone(), theme.status(&task.status)),
            Span::styled(format!("  priority {}", task.priority), theme.dim),
        ]),
        Line::from(vec![
            label("asks"),
            match task
                .description
                .lines()
                .find(|line| !line.trim().is_empty())
            {
                Some(first) => Span::raw(first.trim().to_owned()),
                None => Span::styled("only its title", theme.dim),
            },
        ]),
        Line::from(vec![label("id"), Span::raw(task.id.0.to_string())]),
        Line::from(vec![
            label("repository"),
            Span::raw(format!(
                "{}  {}",
                detail.repository.git_remote_url, detail.repository.default_ref
            )),
        ]),
        Line::from(vec![
            label("base"),
            Span::raw(task.base_sha.clone()),
            Span::styled(
                format!("  created {}", format::ago(app.now, task.created_at)),
                theme.dim,
            ),
        ]),
        lease,
        placement(app, detail, theme),
        Line::from(vec![label("tracker"), Span::raw(link)]),
        Line::from(vec![label("tags"), tags]),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().border_style(theme.dim)),
        area,
    );
}

/// What the task requires, and the slot the planner holds it for.
fn placement(app: &App, detail: &TaskDetailResponse, theme: &Theme) -> Line<'static> {
    let label = Span::styled(format!("{:<11}", "placement"), theme.dim);
    let needs = if detail.requirements.is_empty() {
        "any agent".to_owned()
    } else {
        detail
            .requirements
            .iter()
            .map(|(key, value)| {
                let name = key
                    .strip_prefix("io.magentos.task.requires.")
                    .unwrap_or(key.as_str());
                if value.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name} {value}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    match &detail.reservation {
        Some(reservation) => {
            let (left, _) = format::lease(app.now, reservation.expires_at);
            Line::from(vec![
                label,
                Span::raw(format!("{needs} · reserved for ")),
                Span::styled(app.agent_name(reservation.agent_id), theme.accent),
                Span::styled(
                    format!(" · {:.1} min · {left}", reservation.cost.total()),
                    theme.dim,
                ),
            ])
        }
        None => Line::from(vec![
            label,
            Span::raw(needs),
            Span::styled(" · not reserved", theme.dim),
        ]),
    }
}

fn tabs(app: &App, view: &TaskView, theme: &Theme) -> Line<'static> {
    let changes = app.store.changes(view.id).len();
    let history = app.store.history(view.id).len();
    let tab = |name: String, active: bool| {
        Span::styled(name, if active { theme.focus } else { theme.dim })
    };
    Line::from(vec![
        Span::raw(" "),
        tab(format!("Changes {changes}"), view.tab == Tab::Changes),
        Span::styled(" │ ", theme.dim),
        tab(format!("History {history}"), view.tab == Tab::History),
        Span::styled(" │ ", theme.dim),
        tab("Flow".to_owned(), view.tab == Tab::Flow),
        Span::raw(" "),
    ])
}

/// Why an attempt stopped, in a few words: the operator's note, else the
/// checks that failed, else the worker's outcome.
pub(super) fn attempt_reason(attempt: &TaskAttemptResponse) -> Option<String> {
    if let Some(note) = attempt.rejection_notes.last() {
        return Some(format!("rejected: {note}"));
    }
    if !attempt.failed_checks.is_empty() {
        let checks: Vec<String> = attempt
            .failed_checks
            .iter()
            .map(|check| format!("{} {}", check.name, check.conclusion))
            .collect();
        return Some(checks.join(", "));
    }
    attempt.outcome.clone()
}

fn changes(frame: &mut Frame, area: Rect, app: &App, view: &TaskView, theme: &Theme) {
    let changes = app.store.changes(view.id);
    let history = app
        .store
        .task(view.id)
        .map(|detail| detail.history.as_slice())
        .unwrap_or_default();
    let rows = changes.iter().map(|change| {
        let reason = history
            .iter()
            .find(|attempt| attempt.change_id == change.id)
            .and_then(attempt_reason)
            .unwrap_or_default();
        Row::new([
            Cell::from(Span::styled(
                format::short(&change.id.0.to_string()).to_owned(),
                theme.dim,
            )),
            Cell::from(Span::styled(
                change.status.clone(),
                theme.status(&change.status),
            )),
            Cell::from(change.branch.clone()),
            Cell::from(format::short(&change.result_sha).to_owned()),
            Cell::from(
                match format::profile(
                    change.agent_harness.as_deref(),
                    change.agent_model.as_deref(),
                ) {
                    Some(profile) => profile,
                    None => format::short(&change.proposed_by.0.to_string()).to_owned(),
                },
            ),
            Cell::from(Span::styled(format!("e{}", change.lease_epoch), theme.dim)),
            Cell::from(Span::styled(
                format::ago(app.now, change.created_at),
                theme.dim,
            )),
            Cell::from(Span::styled(reason, theme.warn)),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Length(11),
            Constraint::Fill(1),
            Constraint::Length(8),
            Constraint::Length(24),
            Constraint::Length(4),
            Constraint::Length(14),
            Constraint::Fill(1),
        ],
    )
    .header(
        Row::new([
            "ID", "STATE", "BRANCH", "RESULT", "BY", "", "PROPOSED", "WHY",
        ])
        .style(theme.dim),
    )
    .block(
        Block::bordered()
            .title(tabs(app, view, theme))
            .border_style(theme.focus),
    )
    .row_highlight_style(theme.selected);
    let selected = view.changes.index(changes.iter().map(|change| change.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// The flow a task runs: where it stands and what it waits for.
fn flow(frame: &mut Frame, area: Rect, app: &App, view: &TaskView, theme: &Theme) {
    let block = Block::bordered()
        .title(tabs(app, view, theme))
        .border_style(theme.focus);
    let Some(run) = app.store.flow(view.id) else {
        let text = match app.store.error(&Query::Flow(view.id)) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None if app.store.is_loading(&Query::Flow(view.id)) => {
                Line::styled("loading…", theme.dim)
            }
            None => Line::styled("this task runs no flow", theme.dim),
        };
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    };
    let label = |text: &'static str| Span::styled(format!("{text:<10}"), theme.dim);
    let (status, style) = match run.status {
        FlowRunStatus::Running => ("running", theme.ok),
        FlowRunStatus::WaitingApproval => ("waits for approval", theme.warn),
        FlowRunStatus::Completed => ("completed", theme.dim),
        FlowRunStatus::Stopped => ("stopped: a person decides", theme.danger),
    };
    let mut lines = vec![
        Line::from(vec![label("flow"), Span::raw(run.flow.clone())]),
        Line::from(vec![
            label("step"),
            Span::raw(format!(
                "{} (position {}, try {})",
                run.step_id,
                run.step + 1,
                run.attempt
            )),
        ]),
        Line::from(vec![label("status"), Span::styled(status, style)]),
        Line::from(vec![
            label("pinned"),
            Span::styled(
                if run.flow_revision == 0 {
                    "built-in flow".to_owned()
                } else {
                    format!("revision {}", run.flow_revision)
                },
                theme.dim,
            ),
        ]),
    ];
    if let Some(task) = run.current_task_id {
        lines.push(Line::from(vec![
            label("task"),
            Span::styled(task.0.to_string(), theme.dim),
        ]));
    }
    if run.status == FlowRunStatus::WaitingApproval {
        lines.push(Line::raw(""));
        lines.push(Line::styled("a approves the next step", theme.warn));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn history(frame: &mut Frame, area: Rect, app: &App, view: &TaskView, theme: &Theme) {
    let entries: Vec<&ChangeLogEntry> = app.store.history(view.id).iter().collect();
    let table = history_table(app, &entries, theme).block(
        Block::bordered()
            .title(tabs(app, view, theme))
            .border_style(theme.focus),
    );
    let selected = view.history.index(entries.iter().map(|entry| entry.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// Change-log entries as a table, newest first: when, who, what, and the
/// fields that changed.
pub(super) fn history_table<'a>(
    app: &App,
    entries: &[&ChangeLogEntry],
    theme: &Theme,
) -> Table<'a> {
    let rows = entries.iter().map(|entry| {
        let actor = match entry.actor_kind {
            Some(ActorKind::Operator) => Span::styled("operator", theme.warn),
            Some(ActorKind::Agent) => Span::styled(
                entry
                    .actor
                    .map_or_else(|| "agent".to_owned(), |id| app.agent_name(AgentId(id))),
                theme.accent,
            ),
            Some(ActorKind::Worker) => Span::styled("worker", theme.dim),
            Some(ActorKind::User) => Span::styled(
                entry.actor.map_or_else(
                    || "user".to_owned(),
                    |id| app.user_name(magentos_contracts::UserId(id)),
                ),
                theme.warn,
            ),
            None => Span::styled("—", theme.dim),
        };
        Row::new([
            Cell::from(Span::styled(
                format::ago(app.now, entry.occurred_at),
                theme.dim,
            )),
            Cell::from(actor),
            Cell::from(entry.operation.clone().unwrap_or_default()),
            Cell::from(format!("{} {}", entry.table, entry.change.as_str())),
            Cell::from(Span::styled(format::delta(entry), theme.dim)),
        ])
    });
    Table::new(
        rows,
        [
            Constraint::Length(12),
            Constraint::Length(14),
            Constraint::Length(20),
            Constraint::Length(16),
            Constraint::Fill(1),
        ],
    )
    .header(Row::new(["WHEN", "BY", "OPERATION", "ROW", "FIELDS"]).style(theme.dim))
    .row_highlight_style(theme.selected)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use magentos_contracts::{ChangeId, FailedCheckResponse, TaskAttemptResponse};
    use uuid::Uuid;

    use super::attempt_reason;

    fn attempt() -> TaskAttemptResponse {
        TaskAttemptResponse {
            change_id: ChangeId(Uuid::nil()),
            lease_epoch: 1,
            agent_model: None,
            branch: "magentos/t-e1".to_owned(),
            result_sha: "b".repeat(40),
            status: "rejected".to_owned(),
            created_at: Utc::now(),
            outcome: Some("check test failed".to_owned()),
            failed_checks: Vec::new(),
            rejection_notes: Vec::new(),
        }
    }

    #[test]
    fn a_note_beats_the_checks_and_the_checks_beat_the_outcome() {
        let mut attempt = attempt();
        assert_eq!(
            attempt_reason(&attempt).as_deref(),
            Some("check test failed")
        );
        attempt.failed_checks.push(FailedCheckResponse {
            name: "test".to_owned(),
            conclusion: "failure".to_owned(),
        });
        assert_eq!(attempt_reason(&attempt).as_deref(), Some("test failure"));
        attempt.rejection_notes.push("keeps the old API".to_owned());
        assert_eq!(
            attempt_reason(&attempt).as_deref(),
            Some("rejected: keeps the old API")
        );
    }
}
