//! The analytics view: what is going on now, pushed by the analytics
//! service's live stream, the last days' metrics in scope, by day, and where
//! each alert rule stands. Without the service, it says so and the other
//! views work as before.

use chrono::{DateTime, Utc};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table},
};

use magentos_contracts::{AlertCondition, AlertList, AttemptPhase, LiveSnapshot, MetricResult};

use super::{home::pane, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    query::Query,
};

/// Running attempts listed in the live band; the rest are counted.
const LIVE_ROWS: usize = 4;

/// Each metric's heading and how its values read.
const COLUMNS: [(&str, Kind); 4] = [
    ("ended", Kind::Count),
    ("succeeded", Kind::Ratio),
    ("median time", Kind::Seconds),
    ("cost", Kind::Dollars),
];

#[derive(Clone, Copy)]
enum Kind {
    Count,
    Ratio,
    Seconds,
    Dollars,
}

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let rules = app.store.alerts().map_or(0, |alerts| alerts.rules.len()) as u16;
    let running = app
        .live
        .analytics
        .as_ref()
        .map_or(0, |snapshot| snapshot.running.len().min(LIVE_ROWS)) as u16;
    let [now, top, bottom] = Layout::vertical([
        Constraint::Length(running + 3),
        Constraint::Fill(1),
        Constraint::Length((rules + 2).clamp(3, 12)),
    ])
    .areas(area);
    live(frame, now, app, theme);
    metrics(frame, top, app, home, theme);
    alerts(frame, bottom, app, theme);
}

/// What is going on now, as the live stream last said.
fn live(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(snapshot) = &app.live.analytics else {
        let text = match &app.live.error {
            Some(error) => Line::styled(format!("live: {error}"), theme.danger),
            None => Line::styled("waiting for the live stream…", theme.dim),
        };
        frame.render_widget(
            Paragraph::new(text).block(pane("Now".to_owned(), false, theme)),
            area,
        );
        return;
    };
    let mut lines = vec![live_summary(snapshot, theme)];
    lines.extend(snapshot.running.iter().take(LIVE_ROWS).map(|attempt| {
        let phase = attempt.phase.map_or("·", phase_name);
        let cost = attempt
            .cost_usd
            .map_or_else(|| "·".to_owned(), |cost| format!("${cost:.2}"));
        let task = attempt.task_id.0.to_string();
        let mut spans = vec![
            Span::styled(format!("{:<9}", &task[..8]), theme.text),
            Span::styled(format!("{phase:<8}"), theme.text),
            Span::styled(
                format!("{:>7}", elapsed(app.now, attempt.claimed_at)),
                theme.dim,
            ),
            Span::styled(
                format!(
                    "  {:>9} tok  {cost:>7}",
                    attempt.input_tokens + attempt.output_tokens
                ),
                theme.dim,
            ),
        ];
        if attempt.silent {
            spans.push(Span::styled("  silent", theme.warn));
        }
        Line::from(spans)
    }));
    let title = if app.live.error.is_some() {
        "Now  reconnecting…"
    } else {
        "Now"
    };
    frame.render_widget(
        Paragraph::new(lines).block(pane(title.to_owned(), false, theme)),
        area,
    );
}

/// One line: what runs, waits, and works, and the last minutes.
fn live_summary(snapshot: &LiveSnapshot, theme: &Theme) -> Line<'static> {
    let silent = snapshot
        .running
        .iter()
        .filter(|attempt| attempt.silent)
        .count();
    let claimed: u64 = snapshot.recent.iter().map(|minute| minute.claimed).sum();
    let ended: u64 = snapshot.recent.iter().map(|minute| minute.ended).sum();
    let cost: f64 = snapshot.recent.iter().map(|minute| minute.cost_usd).sum();
    let slots = &snapshot.slots;
    let mut spans = vec![
        Span::styled(format!("running {}", snapshot.running_total), theme.text),
        Span::styled(format!("  waiting {}", snapshot.waiting_total), theme.text),
        Span::styled(
            format!("  slots {}/{} busy", slots.busy, slots.busy + slots.idle),
            theme.dim,
        ),
        Span::styled(
            format!(
                "  {} min: {claimed} claimed, {ended} ended, ${cost:.2}",
                snapshot.recent.len()
            ),
            theme.dim,
        ),
    ];
    if silent > 0 {
        spans.push(Span::styled(format!("  {silent} silent"), theme.warn));
    }
    if !snapshot.alerts.is_empty() {
        spans.push(Span::styled(
            format!("  {} firing", snapshot.alerts.len()),
            theme.danger,
        ));
    }
    Line::from(spans)
}

fn phase_name(phase: AttemptPhase) -> &'static str {
    match phase {
        AttemptPhase::Clone => "clone",
        AttemptPhase::Prepare => "prepare",
        AttemptPhase::Harness => "harness",
        AttemptPhase::Checks => "checks",
        AttemptPhase::Push => "push",
    }
}

/// `since` to `now`, such as `4m12s`.
fn elapsed(now: DateTime<Utc>, since: DateTime<Utc>) -> String {
    let seconds = (now - since).num_seconds().max(0);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// What a query that failed says: the service may simply not be deployed.
fn failure(error: &magentos_client::ApiError) -> String {
    match error.code.as_str() {
        "NOT_FOUND" | "UNAVAILABLE" => {
            "analytics is not answering here: is MAGENTOS_ANALYTICS_URL set?".to_owned()
        }
        _ => error.to_string(),
    }
}

fn metrics(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let query = Query::Analytics(app.scope);
    let mut title = format!("Last {} days", crate::core::query::ANALYTICS_DAYS);
    if app.store.is_loading(&query) {
        title.push_str("  loading…");
    }
    let block = pane(title, home.pane == Pane::Analytics, theme);
    let Some(result) = app.store.analytics(app.scope) else {
        let text = match app.store.error(&query) {
            Some(error) => Line::styled(failure(error), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [freshness, table] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
    frame.render_widget(Paragraph::new(freshness_line(result, theme)), freshness);
    let header = Row::new(
        std::iter::once(Cell::from("day")).chain(COLUMNS.iter().map(|(name, _)| Cell::from(*name))),
    )
    .style(theme.dim);
    let rows: Vec<Row> = result
        .rows
        .iter()
        .rev()
        .map(|row| {
            let day = row
                .first()
                .and_then(serde_json::Value::as_str)
                .and_then(|text| text.parse::<DateTime<Utc>>().ok())
                .map_or_else(|| "?".to_owned(), |day| day.format("%a %d %b").to_string());
            let values = COLUMNS
                .iter()
                .enumerate()
                .map(|(index, (_, kind))| Cell::from(value(row.get(index + 1), *kind)));
            Row::new(std::iter::once(Cell::from(day)).chain(values))
        })
        .collect();
    let rows = if rows.is_empty() {
        vec![Row::new([Cell::from(Span::styled(
            "no attempt ended",
            theme.dim,
        ))])]
    } else {
        rows
    };
    let widths = [
        Constraint::Length(11),
        Constraint::Length(8),
        Constraint::Length(10),
        Constraint::Length(12),
        Constraint::Length(10),
    ];
    frame.render_widget(Table::new(rows, widths).header(header), table);
}

fn freshness_line(result: &MetricResult, theme: &Theme) -> Line<'static> {
    let lag = result.freshness.lag_seconds.unwrap_or_default();
    let style = if lag > 300.0 { theme.warn } else { theme.dim };
    let text = match result.freshness.as_of {
        Some(as_of) => format!(
            "as of {} ({lag:.0}s behind the events)",
            as_of.format("%H:%M UTC"),
        ),
        None => "no event applied yet".to_owned(),
    };
    Line::styled(text, style)
}

fn value(value: Option<&serde_json::Value>, kind: Kind) -> String {
    let Some(number) = value.and_then(serde_json::Value::as_f64) else {
        return "·".to_owned();
    };
    match kind {
        Kind::Count => format!("{number:.0}"),
        Kind::Ratio => format!("{:.0}%", number * 100.0),
        Kind::Seconds if number >= 3600.0 => format!("{:.1}h", number / 3600.0),
        Kind::Seconds if number >= 60.0 => format!("{:.0}m", number / 60.0),
        Kind::Seconds => format!("{number:.0}s"),
        Kind::Dollars => format!("${number:.2}"),
    }
}

fn alerts(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(list) = app.store.alerts() else {
        let text = match app.store.error(&Query::Alerts) {
            Some(error) => Line::styled(failure(error), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(
            Paragraph::new(text).block(pane("Alerts".to_owned(), false, theme)),
            area,
        );
        return;
    };
    let firing = list.rules.iter().filter(|rule| rule.state.firing).count();
    let title = format!("Alerts  {}  firing {firing}", list.rules.len());
    let lines = alert_lines(list, theme);
    frame.render_widget(Paragraph::new(lines).block(pane(title, false, theme)), area);
}

fn alert_lines(list: &AlertList, theme: &Theme) -> Vec<Line<'static>> {
    if list.rules.is_empty() {
        return vec![Line::styled(
            "no rule: magentos analytics define-alert <file.toml>",
            theme.dim,
        )];
    }
    list.rules
        .iter()
        .map(|rule| {
            let (mark, style) = if rule.state.firing {
                ("● firing ", theme.danger)
            } else {
                ("○ ok     ", theme.ok)
            };
            let kind = match &rule.spec.condition {
                AlertCondition::Threshold { .. } => "threshold",
                AlertCondition::BurnRate { .. } => "burn rate",
                AlertCondition::Baseline { .. } => "baseline",
            };
            let value = rule
                .state
                .value
                .map_or_else(|| "·".to_owned(), |value| format!("{value:.3}"));
            Line::from(vec![
                Span::styled(mark, style),
                Span::styled(format!("{:<28}", rule.spec.name), theme.text),
                Span::styled(
                    format!("{kind} on {} = {value}", rule.spec.condition.metric()),
                    theme.dim,
                ),
            ])
        })
        .collect()
}
