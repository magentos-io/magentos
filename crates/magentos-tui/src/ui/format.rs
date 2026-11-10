//! How times and IDs read on screen.

use chrono::{DateTime, Duration, Utc};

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

/// The first eight characters of a Git object ID or UUID.
pub fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};

    use super::{lease, short, span};

    #[test]
    fn spans_read_at_a_glance() {
        assert_eq!(span(Duration::seconds(45)), "45s");
        assert_eq!(span(Duration::seconds(192)), "3m12s");
        assert_eq!(span(Duration::seconds(7_500)), "2h05m");
        assert_eq!(span(Duration::days(4)), "4d");
        assert_eq!(short("0123456789abcdef"), "01234567");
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
}
