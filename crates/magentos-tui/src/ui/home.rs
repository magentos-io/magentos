//! The home screen: what needs the operator, and every task.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Cell, Paragraph, Row, Table, TableState},
};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    attention::{Item, Kind},
    query::{MAX_TASK_PAGES, Query},
};

/// Narrower than this, the two panes stack instead of sitting side by side.
const SIDE_BY_SIDE: u16 = 120;
/// Narrower than this, the task list drops its ID and holder columns.
const FULL_TASK_ROW: u16 = 72;
/// Width from which the tasks table can also show the model each holder declared.
const MODEL_TASK_ROW: u16 = 88;

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let [needs, tasks] = if area.width >= SIDE_BY_SIDE {
        Layout::horizontal([Constraint::Percentage(42), Constraint::Percentage(58)]).areas(area)
    } else {
        Layout::vertical([Constraint::Percentage(40), Constraint::Fill(1)]).areas(area)
    };
    needs_you(frame, needs, app, home, theme);
    task_list(frame, tasks, app, home, theme);
}

fn pane(title: String, focused: bool, theme: &Theme) -> Block<'static> {
    Block::bordered()
        .title(Line::styled(
            format!(" {title} "),
            if focused { theme.focus } else { theme.text },
        ))
        .border_style(if focused { theme.focus } else { theme.dim })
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
        let (style, detail) = match &item.kind {
            Kind::StuckLease { lease_epoch, .. } => (
                theme.danger,
                format!("e{lease_epoch} {}", format::ago(app.now, item.since)),
            ),
            Kind::Failed => (theme.danger, format::ago(app.now, item.since)),
            Kind::Blocked => (theme.warn, format::ago(app.now, item.since)),
            Kind::OpenChange { status, .. } => (
                theme.warn,
                format!("{status} {}", format::ago(app.now, item.since)),
            ),
        };
        Row::new([
            Cell::from(Span::styled(item.kind.label(), style)),
            Cell::from(item.title.clone()),
            Cell::from(Span::styled(detail, theme.dim)),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(6),
            Constraint::Fill(1),
            Constraint::Length(18),
        ],
    )
    .block(block)
    .row_highlight_style(if focused { theme.selected } else { theme.text });
    let selected = home.needs.index(items.iter().map(Item::key));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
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
    } else if more {
        block = block.title_bottom(Line::styled(" more below ", theme.dim));
    }
    let full = area.width >= FULL_TASK_ROW;
    // The column costs title width, so it appears only when a holder declared one.
    let with_model = area.width >= MODEL_TASK_ROW
        && tasks.iter().any(|item| {
            item.lease
                .as_ref()
                .is_some_and(|lease| lease.holder_harness.is_some() || lease.holder_model.is_some())
        });
    let header = if with_model {
        Row::new(["ID", "TITLE", "STATE", "HOLDER", "MODEL", "LEASE"])
    } else if full {
        Row::new(["ID", "TITLE", "STATE", "HOLDER", "LEASE"])
    } else {
        Row::new(["TITLE", "STATE", "LEASE"])
    }
    .style(theme.dim);
    let rows = tasks.iter().map(|item| {
        let task = &item.task;
        let leased = matches!(task.status.as_str(), "claimed" | "running");
        let (holder, model, lease) = match item.lease.as_ref().filter(|_| leased) {
            Some(lease) => {
                let (text, live) = format::lease(app.now, lease.expires_at);
                (
                    Span::raw(format::short(&lease.holder_id.0.to_string()).to_owned()),
                    Span::styled(
                        format::profile(
                            lease.holder_harness.as_deref(),
                            lease.holder_model.as_deref(),
                        )
                        .unwrap_or_default(),
                        theme.dim,
                    ),
                    Span::styled(text, if live { theme.dim } else { theme.danger }),
                )
            }
            None => (Span::raw(""), Span::raw(""), Span::raw("")),
        };
        let title = Cell::from(task.title.clone());
        let state = Cell::from(Span::styled(
            task.status.clone(),
            theme.status(&task.status),
        ));
        if full {
            let mut cells = vec![
                Cell::from(Span::styled(
                    format::short(&task.id.0.to_string()).to_owned(),
                    theme.dim,
                )),
                title,
                state,
                Cell::from(holder),
            ];
            if with_model {
                cells.push(Cell::from(model));
            }
            cells.push(Cell::from(lease));
            Row::new(cells)
        } else {
            Row::new([title, state, Cell::from(lease)])
        }
    });
    let widths = if with_model {
        vec![
            Constraint::Length(8),
            Constraint::Min(12),
            Constraint::Length(15),
            Constraint::Length(8),
            Constraint::Length(24),
            Constraint::Length(16),
        ]
    } else if full {
        vec![
            Constraint::Length(8),
            Constraint::Min(12),
            Constraint::Length(15),
            Constraint::Length(8),
            Constraint::Length(16),
        ]
    } else {
        vec![
            Constraint::Min(12),
            Constraint::Length(15),
            Constraint::Length(16),
        ]
    };
    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(if focused { theme.selected } else { theme.text });
    let selected = home.tasks.index(tasks.iter().map(|item| item.task.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}
