//! The runners view and the attempt screen.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Cell, Paragraph, Row, Table, TableState},
};

use super::{format, theme::Theme};
use crate::core::app::{App, AttemptView, Home};

/// Every agent in scope and what its runner reports.
pub fn runners(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let agents = app.agents();
    let rows: Vec<Row> = agents
        .iter()
        .map(|agent| {
            let draining = app.live.draining.contains(&agent.id);
            let (task, phase, tokens, last) = match app.live.attempt_of(agent.id) {
                Some(attempt) => (
                    format::short(&attempt.task_id.0.to_string()).to_owned(),
                    format!("{:?}", attempt.activity.phase).to_lowercase(),
                    format!(
                        "{} / {}",
                        attempt.activity.input_tokens, attempt.activity.output_tokens
                    ),
                    attempt
                        .last_output_at
                        .map_or_else(|| "—".to_owned(), |at| format::ago(app.now, at)),
                ),
                None => ("—".into(), "idle".into(), String::new(), String::new()),
            };
            Row::new([
                Cell::from(agent.name.clone()),
                Cell::from(task),
                Cell::from(phase),
                Cell::from(if draining { "draining" } else { "" }),
                Cell::from(tokens),
                Cell::from(last),
            ])
        })
        .collect();
    let title = match &app.live.error {
        Some(error) => format!("Runners  {error}"),
        None => format!("Runners  {} working", app.live.attempts.len()),
    };
    let table = Table::new(
        rows,
        [
            Constraint::Fill(1),
            Constraint::Length(9),
            Constraint::Length(12),
            Constraint::Length(9),
            Constraint::Length(17),
            Constraint::Length(12),
        ],
    )
    .header(
        Row::new([
            "AGENT",
            "TASK",
            "PHASE",
            "",
            "TOKENS IN / OUT",
            "LAST OUTPUT",
        ])
        .style(theme.dim),
    )
    .block(Block::bordered().title(title))
    .row_highlight_style(theme.selected);
    let selected = home.runners.index(agents.iter().map(|agent| agent.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

/// One attempt's output, and what was sent to it.
pub fn attempt(frame: &mut Frame, area: Rect, app: &App, view: &AttemptView, theme: &Theme) {
    let messages: Vec<Line> = app
        .live
        .messages
        .iter()
        .filter(|message| message.lease_epoch == app.live.epoch)
        .map(|message| {
            Line::from(vec![
                Span::styled(format!("{:?}  ", message.state).to_lowercase(), theme.dim),
                Span::raw(clean(&message.body)),
            ])
        })
        .collect();
    let height = u16::try_from(messages.len().min(5)).unwrap_or(5);
    let [output, sent] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(if height == 0 { 0 } else { height + 2 }),
    ])
    .areas(area);

    let title = match (&app.live.error, app.live.epoch) {
        (Some(error), _) => format!("Output  {error}"),
        (None, 0) => "Output  none yet".to_owned(),
        (None, epoch) => format!("Output  epoch {epoch}"),
    };
    let room = usize::from(output.height.saturating_sub(2));
    let total = app.live.lines.len();
    let end = total - view.back.min(total.saturating_sub(room));
    let lines: Vec<Line> = app.live.lines[end.saturating_sub(room)..end]
        .iter()
        .map(|line| Line::raw(clean(&line.text)))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(title)),
        output,
    );
    if height > 0 {
        let latest = messages.len() - usize::from(height);
        frame.render_widget(
            Paragraph::new(messages[latest..].to_vec()).block(Block::bordered().title("Messages")),
            sent,
        );
    }
}

/// Output is the harness's own text: no control sequence of it may reach the
/// operator's terminal.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
