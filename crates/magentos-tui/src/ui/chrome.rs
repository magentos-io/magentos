//! The parts around every screen: header, footer, and prompts.

use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};

use magentos_contracts::Principal;
use magentos_ops::Danger;

use super::{
    Chrome,
    keymap::{NORMAL, Scope},
    theme::Theme,
};
use crate::core::{
    action::Action,
    app::{App, DESTRUCTIVE_WORD, Prompt, Purpose, Screen, StreamStatus},
};

/// The top bar: where the console points, who it acts as, and liveness.
pub fn header(frame: &mut Frame, area: Rect, app: &App, chrome: &Chrome, theme: &Theme) {
    let [left, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(10)]).areas(area);
    let who = match app.store.me().map(|me| me.principal) {
        Some(Principal::Operator { label: Some(user) }) => {
            format!("operator as {}", super::format::short(&user.0.to_string()))
        }
        Some(Principal::Operator { label: None }) => "operator".to_owned(),
        Some(Principal::Agent(_)) => "agent token".to_owned(),
        Some(Principal::Worker) => "worker".to_owned(),
        None => "…".to_owned(),
    };
    let (dot, live, style) = match &app.stream {
        StreamStatus::Live => ("●", "live".to_owned(), theme.ok),
        StreamStatus::Connecting => ("◌", "connecting".to_owned(), theme.dim),
        StreamStatus::Reconnecting(reason) => ("◌", format!("reconnecting: {reason}"), theme.warn),
        StreamStatus::Down(_) => ("✕", "live updates stopped".to_owned(), theme.danger),
    };
    let needs = app.needs().len();
    // Most important first: a narrow terminal cuts the end.
    let mut spans = vec![
        Span::styled(" MAGENTOS ", theme.badge),
        Span::styled(format!("  {dot} "), style),
        Span::styled(live, style),
    ];
    if let Some(scope) = app.scope_label() {
        spans.push(Span::styled(format!("   {scope}"), theme.accent));
    }
    if needs > 0 {
        spans.push(Span::styled(format!("   {needs} need you"), theme.warn));
    }
    if !app.running.is_empty() {
        spans.push(Span::styled(
            format!("   {} running", app.running.len()),
            theme.accent,
        ));
    }
    spans.push(Span::styled(format!("   {who}  "), theme.dim));
    spans.push(Span::raw(chrome.api.clone()));
    frame.render_widget(Paragraph::new(Line::from(spans)).style(theme.bar), left);
    let clock = app.now.with_timezone(&chrono::Local).format("%H:%M:%S");
    frame.render_widget(
        Paragraph::new(format!("{clock} "))
            .right_aligned()
            .style(theme.bar),
        right,
    );
}

/// The bottom bar: the latest message, or the keys that matter here.
pub fn footer(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let line = match &app.toast {
        Some(toast) => Line::styled(
            format!(" {}", toast.text),
            if toast.error { theme.danger } else { theme.ok },
        ),
        None => hints(app, theme),
    };
    frame.render_widget(Paragraph::new(line).style(theme.bar), area);
}

fn hints(app: &App, theme: &Theme) -> Line<'static> {
    // The keys worth a reminder on each screen; help lists them all.
    let (place, shown): (Scope, &[Action]) = match app.screen() {
        Screen::Home(_) => (
            Scope::Home,
            &[
                Action::Open,
                Action::NextPane,
                Action::Release,
                Action::Delete,
                Action::Tag,
                Action::Filter,
                Action::Palette,
                Action::Help,
                Action::Quit,
            ],
        ),
        Screen::Task(_) => (
            Scope::Task,
            &[
                Action::Back,
                Action::NextPane,
                Action::Open,
                Action::Release,
                Action::Tag,
                Action::Copy,
                Action::Palette,
                Action::Help,
            ],
        ),
        Screen::Change(_) => (
            Scope::Change,
            &[
                Action::Back,
                Action::Copy,
                Action::CopyCommit,
                Action::Palette,
                Action::Help,
                Action::Quit,
            ],
        ),
        Screen::Help => return Line::styled(" esc back   q quit", theme.dim),
    };
    let mut spans = vec![Span::raw(" ")];
    for binding in NORMAL.iter().filter(|binding| {
        !binding.keys.is_empty() && shown.contains(&binding.action) && binding.scope.covers(place)
    }) {
        spans.push(Span::styled(format!(" {} ", binding.keys), theme.badge));
        spans.push(Span::styled(format!(" {}  ", binding.help), theme.dim));
    }
    Line::from(spans)
}

/// The open prompt, drawn over the screen.
pub fn prompt(frame: &mut Frame, prompt: &Prompt, theme: &Theme) {
    let area = centered(frame.area(), 92, 8);
    frame.render_widget(Clear, area);
    let (title, lines) = match prompt {
        Prompt::Confirm {
            operation,
            key,
            typed,
        } => {
            let spec = operation.spec();
            let ask = match spec.danger {
                Danger::Destructive => Line::from(vec![
                    Span::raw("This cannot be undone. Type "),
                    Span::styled(DESTRUCTIVE_WORD, theme.danger),
                    Span::raw(" and press enter: "),
                    Span::styled(typed.clone(), theme.accent),
                    Span::styled("▏", theme.accent),
                ]),
                Danger::Confirm | Danger::Safe => Line::from(vec![
                    Span::styled("y", theme.badge),
                    Span::raw(" confirm   "),
                    Span::styled("esc", theme.badge),
                    Span::raw(" cancel"),
                ]),
            };
            let lines = vec![
                Line::raw(capitalize(&operation.to_string())),
                Line::raw(""),
                ask,
                Line::raw(""),
                Line::styled(format!("key {key}"), theme.dim),
            ];
            (spec.title, lines)
        }
        Prompt::Input { purpose, text } => {
            let (title, help) = match purpose {
                Purpose::Filter => (
                    "Filter tasks",
                    "words in the title or ID, status:failed, tag:team=payments; empty clears",
                ),
                Purpose::SetTag(_) => ("Set tag", "key or key=value"),
                Purpose::RemoveTag(_) => ("Remove tag", "tag key"),
                Purpose::Command => (
                    "Command",
                    "task <id>, project <name>, repo <name>, all, filter <text>, tag <k=v>, untag <k>, release, delete, refresh, retry, reconnect, help, quit",
                ),
            };
            let lines = vec![
                Line::from(vec![
                    Span::styled("› ", theme.accent),
                    Span::raw(text.clone()),
                    Span::styled("▏", theme.accent),
                ]),
                Line::raw(""),
                Line::styled(help, theme.dim),
            ];
            (title, lines)
        }
    };
    let block = Block::bordered()
        .title(format!(" {title} "))
        .border_style(theme.focus);
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        area,
    );
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A box of at most `width` by `height` in the middle of `area`.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [row] = Layout::vertical([Constraint::Length(height.min(area.height))])
        .flex(Flex::Center)
        .areas(area);
    let [cell] = Layout::horizontal([Constraint::Length(width.min(area.width))])
        .flex(Flex::Center)
        .areas(row);
    cell
}
