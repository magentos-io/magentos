//! How current the facts are: the newest event applied, and how late it was.

use magentos_contracts::Freshness;
use sqlx::PgPool;

/// The freshness of everything applied so far; empty before the first event.
pub async fn current(pool: &PgPool) -> Result<Freshness, sqlx::Error> {
    let latest: Option<(chrono::DateTime<chrono::Utc>, f64)> = sqlx::query_as(
        "SELECT time, EXTRACT(EPOCH FROM applied_at - time)::float8
         FROM raw_events ORDER BY applied_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(Freshness {
        as_of: latest.map(|(time, _)| time),
        lag_seconds: latest.map(|(_, lag)| lag.max(0.0)),
    })
}
