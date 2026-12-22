//! The top-level views: what needs the operator, the tasks, the open changes,
//! the agents, the log, the report, the integration queues, and the
//! dependency graph.

use std::collections::BTreeMap;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span, Text},
    widgets::{Block, Cell, Paragraph, Row, Table, TableState},
};

use magentos_contracts::TaskListItem;

use super::{
    analytics, catalog, connections, documents, format, graph, keymap, live, queues, report, task,
    theme::Theme,
};
use crate::core::{
    action::{Action, View},
    app::{Activity, App, Home, Pane},
    attention::{Item, Kind},
    query::{MAX_TASK_PAGES, Query},
};

/// Narrower than this, the panes stack instead of sitting side by side.
const SIDE_BY_SIDE: u16 = 120;
/// Narrower than this, the task list drops its ID, agent, try, and change
/// columns.
const FULL_TASK_ROW: u16 = 90;
/// Width from which the tasks table names each task's repository, when they
/// are not all of one.
const REPOSITORY_TASK_ROW: u16 = 110;
/// Width from which the tasks table can also show the model each holder declared.
const MODEL_TASK_ROW: u16 = 130;
/// Most rows the needs-you pane takes on the home view, borders included.
const MOST_NEEDS_ROWS: u16 = 14;

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    match home.view {
        View::Home => overview(frame, area, app, home, theme),
        View::Tasks => task_list(frame, area, app, home, theme),
        View::Changes => changes(frame, area, app, home, theme),
        View::Agents => agents(frame, area, app, home, theme),
        View::Runners => live::runners(frame, area, app, home, theme),
        View::Log => log(frame, area, app, home, theme),
        View::Report => report::render(frame, area, app, home, theme),
        View::Queues => queues::render(frame, area, app, home, theme),
        View::Graph => graph::render(frame, area, app, home, theme),
        View::Catalog => catalog::render(frame, area, app, home, theme),
        View::Connections => connections::render(frame, area, app, home, theme),
        View::Analytics => analytics::render(frame, area, app, home, theme),
        View::Documents => documents::render(frame, area, app, home, theme),
    }
}

/// Needs you over the tasks, beside the agents; stacked when narrow.
fn overview(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let needs_rows = (app.needs().len() as u16 * 2 + 2).clamp(3, MOST_NEEDS_ROWS);
    if area.width >= SIDE_BY_SIDE {
        let [left, right] =
            Layout::horizontal([Constraint::Fill(7), Constraint::Fill(5)]).areas(area);
        let [needs, tasks] =
            Layout::vertical([Constraint::Length(needs_rows), Constraint::Fill(1)]).areas(left);
        needs_you(frame, needs, app, home, theme);
        task_list(frame, tasks, app, home, theme);
        agents(frame, right, app, home, theme);
    } else {
        let [needs, tasks, agents_area] = Layout::vertical([
            Constraint::Length(needs_rows),
            Constraint::Fill(2),
            Constraint::Fill(1),
        ])
        .areas(area);
        needs_you(frame, needs, app, home, theme);
        task_list(frame, tasks, app, home, theme);
        agents(frame, agents_area, app, home, theme);
    }
}

pub(super) fn pane(title: String, focused: bool, theme: &Theme) -> Block<'static> {
    Block::bordered()
        .title(Line::styled(
            format!(" {title} "),
            if focused { theme.focus } else { theme.text },
        ))
        .border_style(if focused { theme.focus } else { theme.dim })
}

/// A key and what it does, as the needs-you rows offer them.
fn offer(key: &str, action: Action, what: &str, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans = vec![
        Span::styled(format!(" {key} "), theme.badge),
        Span::styled(format!(" {what}"), theme.dim),
    ];
    if keymap::intervenes(action) {
        spans.push(Span::styled(" ◆", theme.mark));
    }
    spans.push(Span::raw("  "));
    spans
}

fn needs_you(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let items = app.needs();
    let focused = home.pane == Pane::NeedsYou;
    let block = pane(format!("Needs you  {}", items.len()), focused, theme);
    if items.is_empty() {
        let text = if app.store.is_loading(&Query::Attention(app.scope)) {
            "loading…"
        } else {
            "nothing waits on you"
        };
        frame.render_widget(
            Paragraph::new(Line::styled(text, theme.dim)).block(block),
            area,
        );
        return;
    }
    let rows = items.iter().map(|item| {
        let (glyph, style) = match &item.kind {
            Kind::StuckLease { .. } | Kind::Failed => ("✕", theme.danger),
            Kind::Silent { .. } | Kind::Blocked => ("!", theme.warn),
            Kind::OpenChange { status, .. } if status == "validated" => ("●", theme.ok),
            Kind::OpenChange { .. } => ("◌", theme.warn),
        };
        let (what, why, offers) = describe(app, item, theme);
        let label = Text::from(vec![Line::from(vec![
            Span::styled(format!("{glyph} "), style),
            Span::styled(item.kind.label(), style),
        ])]);
        let detail = Text::from(vec![Line::raw(what), Line::styled(why, theme.dim)]);
        Row::new([
            Cell::from(label),
            Cell::from(detail),
            Cell::from(Line::from(offers)),
        ])
        .height(2)
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(10),
            Constraint::Fill(1),
            Constraint::Length(26),
        ],
    )
    .block(block)
    .row_highlight_style(if focused { theme.selected } else { theme.text });
    let selected = home.needs.index(items.iter().map(Item::key));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// What a needs-you row says: what it is about, why it needs the operator,
/// and the keys that settle it.
fn describe(app: &App, item: &Item, theme: &Theme) -> (String, String, Vec<Span<'static>>) {
    let short = format::short(&item.task_id.0.to_string()).to_owned();
    let listed = app.listed_task(item.task_id);
    let tries = listed
        .map(|listed| format!(" · attempt {}", attempts(listed)))
        .unwrap_or_default();
    match &item.kind {
        Kind::StuckLease {
            lease_epoch,
            holder,
        } => (
            format!(
                "{} lease lapsed · {short} {}",
                app.agent_name(*holder),
                item.title
            ),
            format!(
                "lapsed {} · epoch {lease_epoch}{tries} · releasing lets another agent claim it",
                format::ago(app.now, item.since)
            ),
            [
                offer("R", Action::Release, "release", theme),
                offer("⏎", Action::Open, "look", theme),
            ]
            .concat(),
        ),
        Kind::Silent {
            lease_epoch,
            holder,
            lapses_at,
        } => (
            format!(
                "{} stopped renewing · {short} {}",
                app.agent_name(*holder),
                item.title
            ),
            format!(
                "renewal due {} · lapses on its own {} ({}) · epoch {lease_epoch}{tries}",
                format::ago(app.now, item.since),
                format::clock(*lapses_at),
                format::countdown(*lapses_at - app.now),
            ),
            [
                offer("R", Action::Release, "release", theme),
                offer("w", Action::Wait, "wait", theme),
            ]
            .concat(),
        ),
        Kind::OpenChange { change_id, status } => {
            let change = app.open_change(item.task_id);
            let by = change
                .map(|change| app.agent_name(change.proposed_by))
                .unwrap_or_default();
            let why = match status.as_str() {
                "validated" => format!(
                    "{by} · checks passed on {} · waiting on you {}",
                    change.map_or("", |change| format::short(&change.result_sha)),
                    format::ago(app.now, item.since).trim_end_matches(" ago"),
                ),
                "validating" => format!(
                    "{by} · checks running · proposed {}",
                    format::ago(app.now, item.since)
                ),
                _ => format!(
                    "{by} · proposed {}, checks not started",
                    format::ago(app.now, item.since)
                ),
            };
            (
                format!(
                    "{} · {}",
                    format::short(&change_id.0.to_string()),
                    item.title
                ),
                why,
                offer("⏎", Action::Open, "review", theme),
            )
        }
        Kind::Failed => (
            format!("{short} {}", item.title),
            format!(
                "failed{tries} · created {}",
                format::ago(app.now, item.since)
            ),
            [
                offer("e", Action::Requeue, "requeue", theme),
                offer("⏎", Action::Open, "look", theme),
                offer("X", Action::Delete, "delete", theme),
            ]
            .concat(),
        ),
        Kind::Blocked => (
            format!("{short} {}", item.title),
            format!("blocked · created {}", format::ago(app.now, item.since)),
            [
                offer("e", Action::Requeue, "requeue", theme),
                offer("⏎", Action::Open, "look", theme),
            ]
            .concat(),
        ),
    }
}

/// `1/3`: claims used of those allowed.
fn attempts(item: &TaskListItem) -> String {
    format!("{}/{}", item.task.attempts, item.task.max_attempts)
}

fn task_list(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let tasks = app.visible_tasks();
    let focused = home.pane == Pane::Tasks;
    let list = app.task_list();
    let more = app.loaded_tasks().is_some_and(|pages| pages.more);
    let mut title = format!("Tasks  {}{}", tasks.len(), if more { "+" } else { "" });
    if !home.filter.raw.is_empty() {
        title.push_str(&format!("  / {}", home.filter.raw));
    }
    if app.store.task_list(&list).is_none() {
        title.push_str("  loading…");
    }
    let mut block = pane(title, focused, theme);
    if let Some(error) = app.store.error(&Query::Tasks(list.clone())) {
        block = block.title_bottom(Line::styled(format!(" {error} "), theme.danger));
    } else if more && list.pages >= MAX_TASK_PAGES {
        block = block.title_bottom(Line::styled(
            " more tasks than the console loads; narrow with / or :project ",
            theme.warn,
        ));
    } else if !tasks.is_empty() {
        block = block.title_bottom(Line::styled(
            format!(
                " {}{} ",
                summary(&tasks),
                if more { " · more below" } else { "" }
            ),
            theme.dim,
        ));
    }
    let full = area.width >= FULL_TASK_ROW;
    // The column costs title width, so it appears only when a holder declared one.
    let with_model = area.width >= MODEL_TASK_ROW
        && tasks.iter().any(|item| {
            item.lease
                .as_ref()
                .is_some_and(|lease| lease.holder_harness.is_some() || lease.holder_model.is_some())
        });
    // Tasks of several repositories say whose they are.
    let with_repository = area.width >= REPOSITORY_TASK_ROW
        && app.scope.repository.is_none()
        && tasks
            .iter()
            .any(|item| item.task.repository_id != tasks[0].task.repository_id);
    let mut header = vec!["STATUS"];
    if full {
        header.push("TASK");
    }
    if with_repository {
        header.push("REPO");
    }
    header.push("TITLE");
    if full {
        header.push("AGENT");
    }
    if with_model {
        header.push("MODEL");
    }
    header.push("LEASE");
    if full {
        header.extend(["TRY", "CHANGE"]);
    }
    let rows = tasks.iter().map(|item| {
        let task = &item.task;
        let leased = matches!(task.status.as_str(), "claimed" | "running");
        let lease = item.lease.as_ref().filter(|_| leased);
        let mut cells = vec![Cell::from(Span::styled(
            task.status.clone(),
            theme.status(&task.status),
        ))];
        if full {
            cells.push(Cell::from(Span::styled(
                format::short(&task.id.0.to_string()).to_owned(),
                theme.dim,
            )));
        }
        if with_repository {
            cells.push(Cell::from(Span::styled(
                app.repository_name(task.repository_id),
                theme.dim,
            )));
        }
        cells.push(Cell::from(task.title.clone()));
        if full {
            cells.push(Cell::from(match lease {
                Some(lease) => Span::raw(app.agent_name(lease.holder_id)),
                None => Span::styled("—", theme.dim),
            }));
        }
        if with_model {
            cells.push(Cell::from(Span::styled(
                lease
                    .and_then(|lease| {
                        format::profile(
                            lease.holder_harness.as_deref(),
                            lease.holder_model.as_deref(),
                        )
                    })
                    .unwrap_or_default(),
                theme.dim,
            )));
        }
        cells.push(Cell::from(match lease {
            Some(lease) if lease.expires_at > app.now => {
                let late = lease.renew_before().is_some_and(|due| due <= app.now);
                Span::styled(
                    format::countdown(lease.expires_at - app.now),
                    if late { theme.warn } else { theme.accent },
                )
            }
            Some(lease) => Span::styled(
                format!("−{}", format::span(app.now - lease.expires_at)),
                theme.danger,
            ),
            None => Span::styled("—", theme.dim),
        }));
        if full {
            let exhausted = task.attempts >= task.max_attempts;
            cells.push(Cell::from(Span::styled(
                attempts(item),
                if exhausted { theme.danger } else { theme.dim },
            )));
            cells.push(Cell::from(change_cell(app, item, theme)));
        }
        Row::new(cells)
    });
    let mut widths = vec![Constraint::Length(10)];
    if full {
        widths.push(Constraint::Length(8));
    }
    if with_repository {
        widths.push(Constraint::Length(12));
    }
    widths.push(Constraint::Min(12));
    if full {
        widths.push(Constraint::Length(14));
    }
    if with_model {
        widths.push(Constraint::Length(26));
    }
    widths.push(Constraint::Length(8));
    if full {
        widths.extend([Constraint::Length(4), Constraint::Length(17)]);
    }
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(theme.dim))
        .block(block)
        .row_highlight_style(if focused { theme.selected } else { theme.text });
    let selected = home.tasks.index(tasks.iter().map(|item| item.task.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// Where a task's open change stands, such as `✓ wants approval`.
fn change_cell(app: &App, item: &TaskListItem, theme: &Theme) -> Span<'static> {
    match app
        .open_change(item.task.id)
        .map(|change| change.status.as_str())
    {
        Some("validated") => Span::styled("✓ wants approval", theme.ok),
        Some("validating") => Span::styled("◌ validating", theme.warn),
        Some(status) => Span::styled(format!("◌ {status}"), theme.status(status)),
        None => Span::styled("—", theme.dim),
    }
}

/// `4 ready · 2 claimed · 1 failed`: how many tasks are in each state.
fn summary(tasks: &[&TaskListItem]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for item in tasks {
        *counts.entry(item.task.status.as_str()).or_default() += 1;
    }
    let order = [
        "ready",
        "claimed",
        "running",
        "change_proposed",
        "blocked",
        "failed",
        "completed",
    ];
    let mut parts: Vec<String> = order
        .iter()
        .filter_map(|status| {
            counts
                .remove(status)
                .map(|count| format!("{count} {status}"))
        })
        .collect();
    parts.extend(
        counts
            .iter()
            .map(|(status, count)| format!("{count} {status}")),
    );
    parts.join(" · ")
}

fn changes(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let changes = app.store.open_changes(app.scope);
    let focused = home.pane == Pane::Changes;
    let block = pane(format!("Open changes  {}", changes.len()), focused, theme);
    let rows = changes.iter().map(|change| {
        let title = app
            .listed_task(change.task_id)
            .map_or_else(String::new, |item| item.task.title.clone());
        Row::new([
            Cell::from(Span::styled(
                change.status.clone(),
                theme.status(&change.status),
            )),
            Cell::from(Span::styled(
                format::short(&change.id.0.to_string()).to_owned(),
                theme.dim,
            )),
            Cell::from(title),
            Cell::from(app.agent_name(change.proposed_by)),
            Cell::from(change.branch.clone()),
            Cell::from(format::short(&change.result_sha).to_owned()),
            Cell::from(Span::styled(
                format::ago(app.now, change.created_at),
                theme.dim,
            )),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(11),
            Constraint::Length(8),
            Constraint::Fill(2),
            Constraint::Length(14),
            Constraint::Fill(1),
            Constraint::Length(8),
            Constraint::Length(12),
        ],
    )
    .header(
        Row::new([
            "STATUS", "CHANGE", "TASK", "AGENT", "BRANCH", "RESULT", "PROPOSED",
        ])
        .style(theme.dim),
    )
    .block(block)
    .row_highlight_style(if focused { theme.selected } else { theme.text });
    let selected = home.changes.index(changes.iter().map(|change| change.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn agents(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let agents = app.agents();
    let focused = home.pane == Pane::Agents;
    let mut block = pane(format!("Agents  {}", agents.len()), focused, theme);
    if agents.is_empty() {
        let text = if app.store.is_loading(&Query::Agents(app.scope)) {
            "loading…"
        } else {
            "no agent registered in scope"
        };
        frame.render_widget(
            Paragraph::new(Line::styled(text, theme.dim)).block(block),
            area,
        );
        return;
    }
    let mut working = 0;
    let rows: Vec<Row> = agents
        .iter()
        .map(|agent| {
            let activity = app.activity(agent);
            working += usize::from(matches!(activity, Activity::Working(_)));
            let (task, doing, style) = doing(app, &activity, theme);
            Row::new([
                Cell::from(Span::styled(
                    agent.name.clone(),
                    if agent.disabled_at.is_some() {
                        theme.dim
                    } else {
                        theme.text
                    },
                )),
                Cell::from(Span::styled(
                    format::profile(agent.harness.as_deref(), agent.model.as_deref())
                        .unwrap_or_else(|| "—".to_owned()),
                    theme.dim,
                )),
                Cell::from(Span::styled(task, theme.dim)),
                Cell::from(Span::styled(doing, style)),
            ])
        })
        .collect();
    block = block.title_bottom(Line::styled(
        format!(" {working} working · lifecycle through MCP only "),
        theme.dim,
    ));
    let table = Table::new(
        rows,
        [
            Constraint::Length(14),
            Constraint::Length(16),
            Constraint::Length(8),
            Constraint::Fill(1),
        ],
    )
    .header(Row::new(["AGENT", "RUNS ON", "TASK", "DOING"]).style(theme.dim))
    .block(block)
    .row_highlight_style(if focused { theme.selected } else { theme.text });
    let selected = home.agents.index(agents.iter().map(|agent| agent.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// The task an agent works on and what it does, as the agents pane says it.
fn doing(app: &App, activity: &Activity<'_>, theme: &Theme) -> (String, String, Style) {
    let task = |item: &TaskListItem| format::short(&item.task.id.0.to_string()).to_owned();
    match activity {
        Activity::Disabled(at) => (
            "—".to_owned(),
            format!("disabled {}", format::ago(app.now, *at)),
            theme.dim,
        ),
        Activity::Lapsed(item) => {
            let lease = item.lease.as_ref().expect("a lapsed lease");
            (
                task(item),
                format!("✕ lease lapsed {}", format::ago(app.now, lease.expires_at)),
                theme.danger,
            )
        }
        Activity::Silent(item) => {
            let lease = item.lease.as_ref().expect("a silent lease");
            let since = lease.renewed_at.unwrap_or(item.task.created_at);
            (
                task(item),
                format!("! silent {}", format::span(app.now - since)),
                theme.warn,
            )
        }
        Activity::Working(item) => {
            let lease = item.lease.as_ref().expect("a live lease");
            let doing = match lease.renewed_at {
                Some(at) => format!("working · renewed {}", format::ago(app.now, at)),
                None => format!(
                    "working · {} left",
                    format::countdown(lease.expires_at - app.now)
                ),
            };
            (task(item), doing, theme.accent)
        }
        Activity::Waiting(change) => {
            let (doing, style) = match change.status.as_str() {
                "validated" => ("waiting on your approval", theme.ok),
                "validating" => ("waiting on checks", theme.warn),
                _ => ("proposed, checks not started", theme.warn),
            };
            (
                format::short(&change.task_id.0.to_string()).to_owned(),
                doing.to_owned(),
                style,
            )
        }
        Activity::Idle => ("—".to_owned(), "idle".to_owned(), theme.dim),
    }
}

fn log(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let entries: Vec<_> = app.store.log().iter().collect();
    let mut title = format!("Log  {}", entries.len());
    if app.store.is_loading(&Query::Log) {
        title.push_str("  loading…");
    }
    let mut block = pane(title, home.pane == Pane::Log, theme);
    if let Some(error) = app.store.error(&Query::Log) {
        block = block.title_bottom(Line::styled(format!(" {error} "), theme.danger));
    }
    let table = task::history_table(app, &entries, theme).block(block);
    let selected = home.log.index(entries.iter().map(|entry| entry.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}
