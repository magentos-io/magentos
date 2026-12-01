//! Keeping the hourly rollups current (migrations/analytics/0004_rollups.sql).
//!
//! Facts mark the hours they change dirty. A refresh claims dirty hours,
//! recomputes their rollup rows, and clears them, in one transaction, so a
//! query reads either an hour's fresh rollup or its facts, never a stale
//! rollup. Replicas refresh side by side: each claims different hours.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use tokio::sync::watch;

use crate::{
    db,
    semantic::sources::{SOURCES, Source},
};

/// Dirty hours one transaction recomputes.
const BATCH: i64 = 200;
/// Serializes the queue's refresh across replicas.
const QUEUE_LOCK: &str = "io.magentos.analytics.rollup.queue";

/// What a refresh recomputed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Refreshed {
    /// Hours of the attempt and change rollups.
    pub hours: usize,
    /// Hours of the queue's series.
    pub queue_hours: usize,
}

/// Recomputes every dirty hour, and the queue up to the current hour.
pub async fn refresh(pool: &PgPool) -> Result<Refreshed, sqlx::Error> {
    let mut refreshed = Refreshed::default();
    for source in SOURCES.iter().filter(|source| source.rollup.is_some()) {
        loop {
            let hours = refresh_batch(pool, source).await?;
            if hours == 0 {
                break;
            }
            refreshed.hours += hours;
        }
    }
    refreshed.queue_hours = refresh_queue(pool).await?;
    Ok(refreshed)
}

/// Refreshes every `interval` until `shutdown` turns `true`. A failure is
/// logged and retried at the next turn: queries stay exact meanwhile, by
/// reading the facts of the hours still dirty.
pub async fn maintain(pool: PgPool, interval: Duration, mut shutdown: watch::Receiver<bool>) {
    loop {
        match refresh(&pool).await {
            Ok(refreshed) if refreshed != Refreshed::default() => {
                tracing::debug!(?refreshed, "refreshed rollups");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "refreshing rollups failed; retrying"),
        }
        tokio::select! {
            () = tokio::time::sleep(interval) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}

/// Marks every rolled-up hour dirty and drops the queue's series, so the
/// next refresh recomputes them: a rebuilt projection may have changed any.
pub async fn invalidate(transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
    for source in SOURCES.iter() {
        if let Some(rollup) = source.rollup {
            sqlx::query(&format!(
                "INSERT INTO rollup_dirty (source, bucket)
                 SELECT DISTINCT $1, bucket FROM {rollup}
                 ON CONFLICT DO NOTHING"
            ))
            .bind(source.name)
            .execute(&mut **transaction)
            .await?;
        }
    }
    sqlx::query("DELETE FROM rollup_queue_hour")
        .execute(&mut **transaction)
        .await?;
    sqlx::query("DELETE FROM rollup_progress WHERE source = 'queue'")
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

async fn refresh_batch(pool: &PgPool, source: &Source) -> Result<usize, sqlx::Error> {
    let rollup = source.rollup.unwrap_or_else(|| unreachable!("filtered"));
    let mut transaction = db::begin_change(pool, "rollups.refresh", None).await?;
    let hours: Vec<DateTime<Utc>> = sqlx::query_scalar(
        "DELETE FROM rollup_dirty
         WHERE source = $1 AND bucket IN (
             SELECT bucket FROM rollup_dirty WHERE source = $1
             ORDER BY bucket LIMIT $2 FOR UPDATE SKIP LOCKED)
         RETURNING bucket",
    )
    .bind(source.name)
    .bind(BATCH)
    .fetch_all(&mut *transaction)
    .await?;
    if hours.is_empty() {
        return Ok(0);
    }
    sqlx::query(&format!("DELETE FROM {rollup} WHERE bucket = ANY($1)"))
        .bind(&hours)
        .execute(&mut *transaction)
        .await?;

    let dimensions: Vec<&str> = source
        .dimensions
        .iter()
        .map(|(_, column)| *column)
        .collect();
    let mut columns = vec!["time_column", "bucket"];
    columns.extend(&dimensions);
    columns.push("facts");
    let mut aggregates = vec!["count(*)".to_owned()];
    let mut measure_columns = Vec::new();
    for measure in source.measures {
        for (suffix, aggregate) in [
            ("sum", "sum"),
            ("count", "count"),
            ("min", "min"),
            ("max", "max"),
        ] {
            measure_columns.push(format!("{measure}_{suffix}"));
            aggregates.push(format!("{aggregate}(fact.{measure})"));
        }
    }
    let positions = (2..=2 + dimensions.len())
        .map(|position| position.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let (first, last) = (hours[0], hours[hours.len() - 1] + TimeDelta::hours(1));
    for time in source.times {
        sqlx::query(&format!(
            "INSERT INTO {rollup} ({}, {})
             SELECT '{time}', date_trunc('hour', fact.{time}, 'UTC'), {}, {}
             FROM {} fact
             WHERE fact.{time} >= $2 AND fact.{time} < $3
               AND date_trunc('hour', fact.{time}, 'UTC') = ANY($1)
             GROUP BY {positions}",
            columns.join(", "),
            measure_columns.join(", "),
            dimensions
                .iter()
                .map(|column| format!("fact.{column}"))
                .collect::<Vec<_>>()
                .join(", "),
            aggregates.join(", "),
            source.view,
        ))
        .bind(&hours)
        .bind(first)
        .bind(last)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(hours.len())
}

/// Recomputes the queue's series from its earliest dirty hour, or from where
/// it stopped, up to the current hour. Returns how many hours it computed.
async fn refresh_queue(pool: &PgPool) -> Result<usize, sqlx::Error> {
    let mut transaction = db::begin_change(pool, "rollups.refresh", None).await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock(hashtext($1))")
        .bind(QUEUE_LOCK)
        .fetch_one(&mut *transaction)
        .await?;
    if !locked {
        return Ok(0);
    }
    let dirty: Option<DateTime<Utc>> = sqlx::query_scalar(
        "WITH cleared AS (DELETE FROM rollup_dirty WHERE source = 'queue' RETURNING bucket)
         SELECT min(bucket) FROM cleared",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let filled: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT filled_until FROM rollup_progress WHERE source = 'queue'")
            .fetch_optional(&mut *transaction)
            .await?
            .flatten();
    let resume = match filled {
        Some(filled) => Some(filled + TimeDelta::hours(1)),
        None => {
            sqlx::query_scalar("SELECT date_trunc('hour', min(since), 'UTC') FROM waiting")
                .fetch_one(&mut *transaction)
                .await?
        }
    };
    let Some(start) = [dirty, resume].into_iter().flatten().min() else {
        // No task has waited yet.
        transaction.commit().await?;
        return Ok(0);
    };
    let end: DateTime<Utc> = sqlx::query_scalar("SELECT date_trunc('hour', now(), 'UTC')")
        .fetch_one(&mut *transaction)
        .await?;
    if start > end {
        transaction.commit().await?;
        return Ok(0);
    }
    sqlx::query("DELETE FROM rollup_queue_hour WHERE bucket >= $1")
        .bind(start)
        .execute(&mut *transaction)
        .await?;
    // Waiting at the end of the hour: since before it, and not yet over.
    sqlx::query(
        "INSERT INTO rollup_queue_hour (bucket, project_id, repository_id, waiting)
         SELECT hour, repository.project_id, repository.repository_id, count(waiting.task_id)
         FROM generate_series($1::timestamptz, $2::timestamptz, interval '1 hour') AS hour
         CROSS JOIN dim_repository repository
         LEFT JOIN waiting
                ON waiting.repository_id = repository.repository_id
               AND waiting.since < hour + interval '1 hour'
               AND (waiting.until IS NULL OR waiting.until >= hour + interval '1 hour')
         WHERE repository.project_id IS NOT NULL
         GROUP BY 1, 2, 3",
    )
    .bind(start)
    .bind(end)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO rollup_progress (source, filled_until) VALUES ('queue', $1)
         ON CONFLICT (source) DO UPDATE SET filled_until = EXCLUDED.filled_until",
    )
    .bind(end)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let hours = (end - start).num_hours() + 1;
    Ok(usize::try_from(hours).unwrap_or_default())
}
