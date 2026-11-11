//! A lease whose holder may have stopped: how it was renewed, who holds it,
//! what it produced, and the task's timeline, to decide between releasing it
//! and letting it lapse.

use chrono::{DateTime, Utc};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Paragraph, TableState, Wrap},
};

use magentos_contracts::{ChangeLogEntry, LeaseResponse};

use super::{format, task::history_table, theme::Theme};
use crate::core::{
    app::{App, LeaseView},
    query::Query,
    timeline::{self, LeaseStep, Step},
};

pub fn render(frame: &mut Frame, area: Rect, app: &App, view: &LeaseView, theme: &Theme) {
    let [top, cards, history] = Layout::vertical([
        Constraint::Length(7),
        Constraint::Length(7),
        Constraint::Fill(1),
    ])
    .areas(area);
    let Some(lease) = app.lease_of(view.task) else {
        let text = match app.store.error(&Query::Task(view.task)) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(Paragraph::new(text).block(Block::bordered()), top);
        return;
    };
    let steps = timeline::lease_steps(app.store.history(view.task));
    lease_box(frame, top, app, view, lease, &steps, theme);
    let [agent, work] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(cards);
    agent_card(frame, agent, app, lease, theme);
    work_card(frame, work, app, view, theme);

    let entries: Vec<&ChangeLogEntry> = app.store.history(view.task).iter().collect();
    let table = history_table(app, &entries, theme).block(
        Block::bordered()
            .title(format!(
                " Timeline  task {} ",
                format::short(&view.task.0.to_string())
            ))
            .border_style(theme.focus),
    );
    let selected = view.history.index(entries.iter().map(|entry| entry.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, history, &mut state);
}

fn lease_box(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    view: &LeaseView,
    lease: &LeaseResponse,
    steps: &[LeaseStep],
    theme: &Theme,
) {
    let attempt = app
        .listed_task(view.task)
        .map(|item| {
            format!(
                " · attempt {}/{}",
                item.task.attempts, item.task.max_attempts
            )
        })
        .unwrap_or_default();
    let title = format!(
        " Lease  epoch {} · {}{attempt} ",
        lease.epoch,
        app.agent_name(lease.holder_id)
    );
    let cap = app
        .store
        .task(view.task)
        .and_then(|task| {
            app.store
                .projects()
                .iter()
                .find(|project| project.id == task.project_id)
        })
        .map(|project| format!(" · leases last at most {}s", project.max_lease_seconds))
        .unwrap_or_default();
    let expiry = if lease.expires_at > app.now {
        Line::from(vec![
            Span::raw("lapses "),
            Span::styled(format::clock(lease.expires_at), theme.warn),
            Span::raw(format!(
                " in {}",
                format::countdown(lease.expires_at - app.now)
            )),
            Span::styled(cap, theme.dim),
        ])
    } else {
        Line::from(vec![
            Span::styled("lapsed ", theme.danger),
            Span::raw(format!(
                "{} at {}",
                format::ago(app.now, lease.expires_at),
                format::clock(lease.expires_at)
            )),
            Span::styled(cap, theme.dim),
        ])
    };
    let width = area.width.saturating_sub(2) as usize;
    let ours: Vec<&LeaseStep> = steps
        .iter()
        .filter(|step| step.epoch == lease.epoch)
        .collect();
    let calls: Vec<String> = ours
        .iter()
        .map(|step| {
            let name = match step.step {
                Step::Claim => "claim",
                Step::Renew => "renew",
                Step::Release => "release",
            };
            format!("{name} {}", format::clock(step.at))
        })
        .collect();
    let rhythm = match timeline::rhythm(steps, lease.epoch, app.now) {
        Some(rhythm) => {
            let longest = rhythm.silent > rhythm.longest;
            Line::from(vec![
                Span::styled("rhythm  ", theme.dim),
                Span::raw(format!(
                    "a renew every {}–{} · ",
                    format::span(rhythm.shortest),
                    format::span(rhythm.longest)
                )),
                Span::styled(
                    format!(
                        "silent {}{}",
                        format::span(rhythm.silent),
                        if longest { ", the longest gap yet" } else { "" }
                    ),
                    if longest { theme.warn } else { theme.dim },
                ),
            ])
        }
        None => Line::styled("rhythm  not renewed yet", theme.dim),
    };
    let lines = vec![
        expiry,
        bar(&ours, lease.expires_at, app.now, width, theme),
        Line::styled(calls.join("  "), theme.dim),
        rhythm,
    ];
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(title).border_style(theme.focus)),
        area,
    );
}

/// The lease from its claim to its lapse on one line: `▮` at each call, `│`
/// now, `✕` at the lapse, dotted where nothing renewed it.
fn bar(
    steps: &[&LeaseStep],
    expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let Some(start) = steps.first().map(|step| step.at) else {
        return Line::raw("");
    };
    let end = expires_at.max(now);
    let total = (end - start).num_milliseconds().max(1) as f64;
    let cells = width.max(2) - 1;
    let at = |time: DateTime<Utc>| {
        let share = (time - start).num_milliseconds() as f64 / total;
        ((share * cells as f64).round() as usize).min(cells)
    };
    let last = steps.last().map_or(start, |step| step.at);
    let mut line: Vec<(char, bool)> = (0..=cells)
        .map(|cell| {
            let dotted = cell > at(last);
            (if dotted { '┄' } else { '─' }, dotted)
        })
        .collect();
    for step in steps {
        line[at(step.at)] = ('▮', false);
    }
    line[at(expires_at)] = ('✕', true);
    line[at(now)] = ('│', false);
    let spans = line.into_iter().map(|(glyph, dotted)| {
        Span::styled(
            glyph.to_string(),
            match glyph {
                '✕' => theme.danger,
                '│' => theme.accent,
                _ if dotted => theme.warn,
                _ => theme.dim,
            },
        )
    });
    Line::from(spans.collect::<Vec<_>>())
}

fn agent_card(frame: &mut Frame, area: Rect, app: &App, lease: &LeaseResponse, theme: &Theme) {
    let agent = app.agent(lease.holder_id);
    let label = |text: &'static str| Span::styled(format!("{text:<9}"), theme.dim);
    let profile = format::profile(
        lease.holder_harness.as_deref(),
        lease.holder_model.as_deref(),
    )
    .unwrap_or_else(|| "no profile declared".to_owned());
    let token = app
        .store
        .agent_tokens(lease.holder_id)
        .iter()
        .rev()
        .find(|token| token.revoked_at.is_none())
        .map_or_else(
            || Span::styled("no active token", theme.danger),
            |token| {
                Span::raw(format!(
                    "{}… · issued {}{}",
                    token.prefix,
                    format::clock(token.created_at),
                    token
                        .expires_at
                        .map(|at| format!(" · expires {}", format::clock(at)))
                        .unwrap_or_default()
                ))
            },
        );
    let status = match agent.and_then(|agent| agent.disabled_at) {
        Some(at) => Span::styled(
            format!("disabled {}", format::ago(app.now, at)),
            theme.danger,
        ),
        None => Span::styled("active", theme.ok),
    };
    let renewed = match lease.renewed_at {
        Some(at) => format!("{} ({})", format::clock(at), format::ago(app.now, at)),
        None => "unknown".to_owned(),
    };
    // Leases are listed only for tasks that may need the operator.
    let held = app
        .store
        .attention(app.scope)
        .iter()
        .filter(|item| {
            item.lease
                .as_ref()
                .is_some_and(|other| other.holder_id == lease.holder_id)
        })
        .count();
    let held = format!("{held} lease{}", if held == 1 { "" } else { "s" });
    let lines = vec![
        Line::from(vec![
            label("runs on"),
            Span::raw(profile),
            Span::raw(" · "),
            status,
        ]),
        Line::from(vec![label("token"), token]),
        Line::from(vec![label("renewed"), Span::raw(renewed)]),
        Line::from(vec![label("holds"), Span::raw(held)]),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(format!(" Agent  {} ", app.agent_name(lease.holder_id)))
                    .border_style(theme.dim),
            )
            .wrap(Wrap { trim: true }),
        area,
    );
}

/// What the lease produced so far: its changes, or that none was proposed.
fn work_card(frame: &mut Frame, area: Rect, app: &App, view: &LeaseView, theme: &Theme) {
    let changes = app.store.changes(view.task);
    let lines = match changes.last() {
        Some(change) => vec![
            Line::from(vec![
                Span::styled("branch   ", theme.dim),
                Span::raw(change.branch.clone()),
            ]),
            Line::from(vec![
                Span::styled("result   ", theme.dim),
                Span::raw(format::short(&change.result_sha).to_owned()),
                Span::styled(
                    format!(" on {}", format::short(&change.base_sha)),
                    theme.dim,
                ),
                Span::raw(" · "),
                Span::styled(change.status.clone(), theme.status(&change.status)),
            ]),
            Line::styled(
                format!(
                    "proposed {} under epoch {}",
                    format::ago(app.now, change.created_at),
                    change.lease_epoch
                ),
                theme.dim,
            ),
            Line::styled("Releasing keeps the branch and its changes.", theme.dim),
        ],
        None => vec![
            Line::raw("no change proposed under this task yet"),
            Line::styled(
                "Whatever the agent pushed stays on its branch whatever you choose.",
                theme.dim,
            ),
        ],
    };
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(format!(" Work  {} ", changes.len()))
                    .border_style(theme.dim),
            )
            .wrap(Wrap { trim: true }),
        area,
    );
}
