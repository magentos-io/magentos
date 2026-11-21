//! The report: how often the operator stepped in against the changes that
//! landed, and the deliveries the worker gave up on.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use magentos_contracts::InterventionReportResponse;

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    query::Query,
};

/// Heights of a sparkline's bars, lowest first.
const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// Narrower than this, the operations go under the sparklines.
const SIDE_BY_SIDE: u16 = 100;

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let [top, bottom] = Layout::vertical([Constraint::Length(9), Constraint::Fill(1)]).areas(area);
    interventions(frame, top, app, theme);
    dead_letters(frame, bottom, app, home, theme);
}

/// One bar per value, scaled to the largest.
pub fn sparkline(values: &[u32]) -> String {
    let most = values.iter().copied().max().unwrap_or(0);
    values
        .iter()
        .map(|&value| match value {
            0 => '·',
            value => BARS[((value * (BARS.len() as u32 - 1)).div_ceil(most.max(1))) as usize],
        })
        .collect()
}

fn interventions(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let mut title = "Interventions".to_owned();
    if app.store.is_loading(&Query::Report) {
        title.push_str("  loading…");
    }
    let block = super::home::pane(title, false, theme);
    let Some(report) = app.store.report() else {
        let text = match app.store.error(&Query::Report) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let (trend, operations) = if inner.width >= SIDE_BY_SIDE {
        let [left, right] =
            Layout::horizontal([Constraint::Fill(3), Constraint::Fill(2)]).areas(inner);
        (left, right)
    } else {
        let [top, bottom] =
            Layout::vertical([Constraint::Length(4), Constraint::Fill(1)]).areas(inner);
        (top, bottom)
    };
    frame.render_widget(Paragraph::new(trend_lines(report, theme)), trend);
    frame.render_widget(Paragraph::new(operation_lines(report, theme)), operations);
}

/// The two sparklines over the days, and the totals.
fn trend_lines(report: &InterventionReportResponse, theme: &Theme) -> Vec<Line<'static>> {
    let label = |text: &'static str| Span::styled(format!("{text:<14}"), theme.dim);
    let stepped_in: Vec<u32> = report.days.iter().map(|day| day.interventions).collect();
    let integrated: Vec<u32> = report.days.iter().map(|day| day.integrated).collect();
    let range = match (report.days.first(), report.days.last()) {
        (Some(first), Some(last)) => format!(
            "{} → {}",
            first.date.format("%b %-d"),
            last.date.format("%b %-d")
        ),
        _ => String::new(),
    };
    let ratio = report.per_integrated.map_or_else(
        || "nothing merged yet".to_owned(),
        |ratio| format!("{ratio:.2} per change merged"),
    );
    let ratio_style = match report.per_integrated {
        Some(ratio) if ratio <= 0.5 => theme.ok,
        Some(ratio) if ratio <= 1.0 => theme.warn,
        Some(_) => theme.danger,
        None => theme.dim,
    };
    vec![
        Line::from(vec![
            label("stepped in"),
            Span::styled(sparkline(&stepped_in), theme.warn),
            Span::raw(format!("  {}", report.interventions)),
        ]),
        Line::from(vec![
            label("merged"),
            Span::styled(sparkline(&integrated), theme.ok),
            Span::raw(format!("  {}", report.integrated)),
        ]),
        Line::from(vec![
            label(""),
            Span::styled(format!("{range}, {} days", report.days.len()), theme.dim),
        ]),
        Line::from(vec![label("so"), Span::styled(ratio, ratio_style)]),
    ]
}

/// What the operator did, most often first.
fn operation_lines(report: &InterventionReportResponse, theme: &Theme) -> Vec<Line<'static>> {
    if report.operations.is_empty() {
        return vec![Line::styled(
            "the agents and the worker got on alone",
            theme.ok,
        )];
    }
    report
        .operations
        .iter()
        .map(|count| {
            Line::from(vec![
                Span::styled(format!("{:>4}  ", count.count), theme.text),
                Span::styled(count.operation.clone(), theme.dim),
            ])
        })
        .collect()
}

fn dead_letters(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let dead_letters = app.store.dead_letters();
    let mut title = format!("Dead letters  {}", dead_letters.len());
    if app.store.is_loading(&Query::DeadLetters) {
        title.push_str("  loading…");
    }
    let focused = home.pane == Pane::DeadLetters;
    let mut block = super::home::pane(title, focused, theme);
    if let Some(error) = app.store.error(&Query::DeadLetters) {
        block = block.title_bottom(Line::styled(format!(" {error} "), theme.danger));
    }
    if dead_letters.is_empty() && app.store.error(&Query::DeadLetters).is_none() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                "none: the worker delivered everything",
                theme.dim,
            ))
            .block(block),
            area,
        );
        return;
    }
    let rows = dead_letters.iter().map(|dead| {
        Row::new([
            Cell::from(format::short(&dead.id.to_string()).to_owned()),
            Cell::from(
                dead.event_type
                    .trim_start_matches("io.magentos.")
                    .to_owned(),
            ),
            Cell::from(format!(
                "{} {}",
                dead.aggregate_type,
                format::short(&dead.aggregate_id.to_string())
            )),
            Cell::from(dead.attempts.to_string()),
            Cell::from(Span::styled(
                format::ago(app.now, dead.dead_lettered_at),
                theme.dim,
            )),
            Cell::from(Span::styled(
                dead.last_error.clone().unwrap_or_default(),
                theme.danger,
            )),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Length(26),
            Constraint::Length(17),
            Constraint::Length(5),
            Constraint::Length(9),
            Constraint::Fill(1),
        ],
    )
    .header(Row::new(["id", "event", "about", "tries", "died", "last error"]).style(theme.dim))
    .row_highlight_style(if focused { theme.selected } else { theme.text })
    .block(block);
    let selected = home
        .dead_letters
        .index(dead_letters.iter().map(|dead| dead.id));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

#[cfg(test)]
mod tests {
    use super::sparkline;

    #[test]
    fn a_sparkline_scales_to_its_largest_value_and_dots_the_empty_days() {
        assert_eq!(sparkline(&[0, 1, 2, 4]), "·▃▅█");
        assert_eq!(sparkline(&[3, 3]), "██");
        assert_eq!(sparkline(&[]), "");
    }
}
