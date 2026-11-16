//! Key bindings and what this token may do, from the same tables the console
//! runs on.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Cell, Paragraph, Row, Table, Wrap},
};

use magentos_ops::CATALOG;

use super::{
    keymap::{CATALOG_KEYS, CONNECTIONS_KEYS, NORMAL, Scope},
    theme::Theme,
};
use crate::core::app::App;

pub fn render(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let [keys, operations] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(area);
    let rows = NORMAL
        .iter()
        .chain(CATALOG_KEYS)
        .chain(CONNECTIONS_KEYS)
        .filter(|binding| !binding.keys.is_empty())
        .map(|binding| {
            let help = match binding.scope {
                Scope::Catalog => format!("{} (catalog)", binding.help),
                Scope::Connections => format!("{} (connections)", binding.help),
                _ => binding.help.to_owned(),
            };
            Row::new([
                Cell::from(Span::styled(binding.keys, theme.accent)),
                Cell::from(help),
            ])
        });
    frame.render_widget(
        Table::new(rows, [Constraint::Length(8), Constraint::Fill(1)])
            .block(Block::bordered().title(" Keys ").border_style(theme.focus)),
        keys,
    );

    let mut lines: Vec<Line> = CATALOG
        .iter()
        .map(|spec| {
            let (mark, style, note) = if app.can(spec.capability) {
                ("●", theme.ok, "")
            } else {
                ("○", theme.dim, "  not offered to this token")
            };
            Line::from(vec![
                Span::styled(format!("{mark} "), style),
                Span::raw(spec.title),
                Span::styled(note, theme.dim),
            ])
        })
        .collect();
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "Operations come from GET /v1/me: a newer console hides what an older API lacks.",
        theme.dim,
    ));
    if let Some(me) = app.store.me() {
        lines.push(Line::styled(
            format!("API {}", me.server_version),
            theme.dim,
        ));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(" Operations ")
                    .border_style(theme.dim),
            )
            .wrap(Wrap { trim: true }),
        operations,
    );
}
