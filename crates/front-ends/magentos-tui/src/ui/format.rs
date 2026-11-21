//! How times and IDs read on screen.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{ChangeKind, ChangeLogEntry};
use serde_json::Value;

/// Longest value shown inline in a history row.
const SHORT_VALUE: usize = 24;

/// A span such as `45s`, `3m12s`, `2h05m`, or `4d`.
pub fn span(duration: Duration) -> String {
    let seconds = duration.num_seconds().abs();
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        3600..86_400 => format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// How long ago `then` was, such as `3m12s ago`.
pub fn ago(now: DateTime<Utc>, then: DateTime<Utc>) -> String {
    format!("{} ago", span(now - then))
}

/// A lease's remaining time, or how long ago it ran out.
pub fn lease(now: DateTime<Utc>, expires_at: DateTime<Utc>) -> (String, bool) {
    if expires_at > now {
        (format!("{} left", span(expires_at - now)), true)
    } else {
        (format!("expired {}", ago(now, expires_at)), false)
    }
}

/// A wall-clock time in the operator's zone, such as `14:04:27`.
pub fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&chrono::Local)
        .format("%H:%M:%S")
        .to_string()
}

/// A countdown such as `01:05`, or `1:02:05` past an hour.
pub fn countdown(left: Duration) -> String {
    let seconds = left.num_seconds().max(0);
    match seconds {
        0..3600 => format!("{:02}:{:02}", seconds / 60, seconds % 60),
        _ => format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds % 3600 / 60,
            seconds % 60
        ),
    }
}

/// The harness and model an agent declared, such as `opencode/qwen3-coder-30b`,
/// or `None` when it declared neither.
pub fn profile(harness: Option<&str>, model: Option<&str>) -> Option<String> {
    match (harness, model) {
        (Some(harness), Some(model)) => Some(format!("{harness}/{model}")),
        (Some(only), None) | (None, Some(only)) => Some(only.to_owned()),
        (None, None) => None,
    }
}

/// The first eight characters of a Git object ID or UUID.
/// `text` broken at spaces into rows of at most `width` characters; a word
/// longer than a row is cut.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in text.split(' ') {
        let mut word: Vec<char> = word.chars().collect();
        let used = row.chars().count();
        if used > 0 && used + 1 + word.len() <= width {
            row.push(' ');
        } else if used > 0 {
            rows.push(std::mem::take(&mut row));
        }
        while word.len() > width {
            rows.push(word.drain(..width).collect());
        }
        row.extend(word);
    }
    rows.push(row);
    rows
}

pub fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// What an entry changed: the fields of a created or deleted row, and
/// `field before→after` for an updated one when both values are short.
pub fn delta(entry: &ChangeLogEntry) -> String {
    let fields = entry.delta.iter().map(|(field, change)| {
        match (entry.change, inline(&change.before), inline(&change.after)) {
            (ChangeKind::Update, Some(before), Some(after)) => {
                format!("{field} {before}→{after}")
            }
            _ => field.clone(),
        }
    });
    fields.collect::<Vec<_>>().join(", ")
}

/// A JSON value short enough to show inline.
fn inline(value: &Value) -> Option<String> {
    match value {
        Value::Null => Some("∅".to_owned()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Number(value) => Some(value.to_string()),
        Value::String(value) if value.chars().count() <= SHORT_VALUE => Some(value.clone()),
        Value::String(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};
    use magentos_contracts::ChangeKind;
    use serde_json::json;

    use super::{delta, lease, profile, short, span, wrap};
    use crate::core::fixtures::entry;

    #[test]
    fn an_update_shows_short_values_and_a_new_row_its_fields() {
        let updated = entry(
            1,
            "tasks",
            ChangeKind::Update,
            &[],
            &[
                ("status", json!("claimed"), json!("ready")),
                ("version", json!(3), json!(4)),
                ("description", json!("a"), json!("x".repeat(40))),
            ],
        );
        assert_eq!(
            delta(&updated),
            "description, status claimed→ready, version 3→4"
        );

        let created = entry(
            2,
            "tasks",
            ChangeKind::Insert,
            &[],
            &[("status", json!(null), json!("ready"))],
        );
        assert_eq!(delta(&created), "status");
    }

    #[test]
    fn spans_read_at_a_glance() {
        assert_eq!(span(Duration::seconds(45)), "45s");
        assert_eq!(span(Duration::seconds(192)), "3m12s");
        assert_eq!(span(Duration::seconds(7_500)), "2h05m");
        assert_eq!(span(Duration::days(4)), "4d");
        assert_eq!(short("0123456789abcdef"), "01234567");
    }

    #[test]
    fn a_profile_names_the_harness_and_the_model() {
        assert_eq!(
            profile(Some("opencode"), Some("qwen3")),
            Some("opencode/qwen3".to_owned())
        );
        assert_eq!(profile(None, Some("qwen3")), Some("qwen3".to_owned()));
        assert_eq!(profile(Some("goose"), None), Some("goose".to_owned()));
        assert_eq!(profile(None, None), None);
    }

    #[test]
    fn a_lease_counts_down_then_reports_its_expiry() {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();

        assert_eq!(
            lease(now, now + Duration::seconds(80)),
            ("1m20s left".to_owned(), true)
        );
        assert_eq!(
            lease(now, now - Duration::seconds(30)),
            ("expired 30s ago".to_owned(), false)
        );
    }

    #[test]
    fn wrapping_breaks_at_spaces_and_cuts_only_overlong_words() {
        assert_eq!(wrap("a bb ccc", 4), ["a bb", "ccc"]);
        assert_eq!(wrap("abcdefghij x", 4), ["abcd", "efgh", "ij x"]);
        assert_eq!(wrap("", 4), [""]);
    }
}
