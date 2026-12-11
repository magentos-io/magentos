//! `GET /analytics/v1/live`: what is going on now, pushed as server-sent
//! events.
//!
//! One listener per process learns from PostgreSQL that an event was applied
//! or an alert changed (`pg_notify` on `magentos_analytics_live`, from
//! migrations/analytics/0013_live.sql) and wakes the streams, which then take
//! a snapshot themselves within the caller's scope: a lost notification
//! delays a snapshot but never loses one, and any replica serves any stream.

use std::{
    collections::BTreeMap,
    convert::Infallible,
    future::pending,
    sync::{Arc, OnceLock},
    time::Duration,
};

use axum::response::sse::Event;
use chrono::{DateTime, DurationRound, TimeDelta, Utc};
use magentos_contracts::{
    ANALYTICS_LIVE_EVENT, AgentId, AttemptPhase, LIVE_RECENT_MINUTES, LiveAlert, LiveAttempt,
    LiveMinute, LiveQueue, LiveSlots, LiveSnapshot, MAX_LIVE_ATTEMPTS, MAX_LIVE_QUEUES, ProjectId,
    RepositoryId, SILENT_ATTEMPT_SECONDS, TaskId,
};
use sqlx::{PgPool, postgres::PgListener};
use tokio::{
    sync::{broadcast, mpsc, watch},
    time::{Instant, sleep, sleep_until},
};
use tokio_stream::{Stream, StreamExt, wrappers::ReceiverStream};
use uuid::Uuid;

use crate::{alerts, auth::Scope, db, error::AnalyticsError, freshness};

/// The channel migrations/analytics/0013_live.sql notifies.
pub const CHANNEL: &str = "magentos_analytics_live";

const BUFFERED_EVENTS: usize = 4;
const WAKES: usize = 64;
/// How often a quiet stream takes a snapshot anyway: attempts turn silent
/// and minutes pass without any event.
const REREAD_INTERVAL: Duration = Duration::from_secs(15);
/// Least time between two snapshots of one stream.
const SNAPSHOT_PAUSE: Duration = Duration::from_secs(1);
/// How long a stream lasts. The client then reconnects and is authorized
/// again, so access that was taken away does not last.
const LIFETIME: Duration = Duration::from_secs(300);
const RECONNECT_PAUSE: Duration = Duration::from_secs(5);

/// Wakes this process's live streams when the facts change.
#[derive(Clone)]
pub struct LiveFeed {
    inner: Arc<Inner>,
}

struct Inner {
    pool: PgPool,
    wakes: broadcast::Sender<()>,
    listening: OnceLock<()>,
    shutdown: watch::Receiver<bool>,
}

impl LiveFeed {
    /// A feed over `pool` whose streams end when `shutdown` turns `true`.
    /// Its listener starts with the first subscriber.
    pub fn new(pool: PgPool, shutdown: watch::Receiver<bool>) -> Self {
        let (wakes, _) = broadcast::channel(WAKES);
        Self {
            inner: Arc::new(Inner {
                pool,
                wakes,
                listening: OnceLock::new(),
                shutdown,
            }),
        }
    }

    /// Wakes whenever an event was applied or an alert changed.
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        let wakes = self.inner.wakes.subscribe();
        self.inner.listening.get_or_init(|| {
            tokio::spawn(listen(
                self.inner.pool.clone(),
                self.inner.wakes.clone(),
                self.inner.shutdown.clone(),
            ));
        });
        wakes
    }

    /// Snapshots of what `scope` may see: one now, then one whenever it
    /// changes.
    pub fn stream(&self, scope: Scope) -> impl Stream<Item = Result<Event, Infallible>> + use<> {
        let (sender, receiver) = mpsc::channel(BUFFERED_EVENTS);
        let pool = self.inner.pool.clone();
        let wakes = self.subscribe();
        let mut shutdown = self.inner.shutdown.clone();
        let client = sender.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = relay(pool, wakes, sender, scope) => {}
                () = client.closed() => {}
                () = sleep(LIFETIME) => {}
                () = stopped(&mut shutdown) => {}
            }
        });
        ReceiverStream::new(receiver).map(Ok)
    }
}

async fn listen(pool: PgPool, wakes: broadcast::Sender<()>, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            Err(error) = relay_notifications(&pool, &wakes) => {
                tracing::warn!(%error, "the live listener failed; reconnecting");
            }
            () = stopped(&mut shutdown) => return,
        }
        if pool.is_closed() {
            return;
        }
        sleep(RECONNECT_PAUSE).await;
    }
}

/// Returns once `shutdown` turns `true`; never when nobody can stop.
async fn stopped(shutdown: &mut watch::Receiver<bool>) {
    if shutdown.wait_for(|stop| *stop).await.is_err() {
        pending::<()>().await;
    }
}

/// Wakes the streams on each notification, until the connection fails.
async fn relay_notifications(
    pool: &PgPool,
    wakes: &broadcast::Sender<()>,
) -> Result<Infallible, sqlx::Error> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen(CHANNEL).await?;
    loop {
        // Reconnects by itself: streams re-read on their own clock meanwhile.
        listener.recv().await?;
        // Nobody listening is not a failure.
        let _ = wakes.send(());
    }
}

/// Waits for a change, or until it is time to look anyway.
async fn wake(wakes: &mut broadcast::Receiver<()>) {
    let deadline = Instant::now() + REREAD_INTERVAL;
    tokio::select! {
        received = wakes.recv() => {
            if let Err(broadcast::error::RecvError::Closed) = received {
                sleep_until(deadline).await;
            }
        }
        () = sleep_until(deadline) => {}
    }
}

async fn relay(
    pool: PgPool,
    mut wakes: broadcast::Receiver<()>,
    sender: mpsc::Sender<Event>,
    scope: Scope,
) {
    let mut previous: Option<LiveSnapshot> = None;
    loop {
        // Drained before reading, so a change made meanwhile wakes the wait.
        while wakes.try_recv().is_ok() {}
        let snapshot = match snapshot(&pool, scope, Utc::now()).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(%error, "ending a live stream: it cannot be read");
                return;
            }
        };
        if previous
            .as_ref()
            .is_none_or(|previous| !same(previous, &snapshot))
        {
            let Ok(event) = Event::default()
                .event(ANALYTICS_LIVE_EVENT)
                .json_data(&snapshot)
            else {
                return;
            };
            if sender.send(event).await.is_err() {
                return;
            }
            previous = Some(snapshot);
        }
        sleep(SNAPSHOT_PAUSE).await;
        wake(&mut wakes).await;
    }
}

/// Whether two snapshots say the same, whenever each was taken.
fn same(a: &LiveSnapshot, b: &LiveSnapshot) -> bool {
    LiveSnapshot {
        at: b.at,
        ..a.clone()
    } == *b
}

#[derive(sqlx::FromRow)]
struct RunningRow {
    task_id: Uuid,
    lease_epoch: i64,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    agent_id: Option<Uuid>,
    harness: Option<String>,
    model: Option<String>,
    attempt: Option<i32>,
    claimed_at: DateTime<Utc>,
    last_renewed_at: Option<DateTime<Utc>>,
    phase: Option<String>,
    phase_started_at: Option<DateTime<Utc>>,
    input_tokens: i64,
    output_tokens: i64,
    cost_usd: Option<f64>,
    total: i64,
}

#[derive(sqlx::FromRow)]
struct QueueRow {
    project_id: Uuid,
    repository_id: Uuid,
    waiting: i64,
    oldest_since: DateTime<Utc>,
    total: i64,
}

#[derive(sqlx::FromRow)]
struct SlotsRow {
    hosts: i64,
    busy: i64,
    idle: i64,
    stale: i64,
}

#[derive(sqlx::FromRow)]
struct MinuteRow {
    minute: DateTime<Utc>,
    claimed: i64,
    ended: i64,
    integrated: i64,
    cost_usd: f64,
}

/// What `scope` may see going on at `now`.
pub async fn snapshot(
    pool: &PgPool,
    scope: Scope,
    now: DateTime<Utc>,
) -> Result<LiveSnapshot, AnalyticsError> {
    let freshness = freshness::current(pool).await?;
    let alerts = alerts::list(pool, scope)
        .await?
        .rules
        .into_iter()
        .filter(|rule| rule.state.firing)
        .map(|rule| LiveAlert {
            metric: rule.spec.condition.metric().clone(),
            rule: rule.spec.name,
            project_id: rule.spec.project,
            value: rule.state.value,
            since: rule.state.since,
        })
        .collect();

    let mut transaction = db::begin_read(pool, scope).await?;
    let running: Vec<RunningRow> = sqlx::query_as(
        "SELECT task_id, lease_epoch, project_id, repository_id, agent_id, harness, model,
                attempt, claimed_at, last_renewed_at, phase, phase_started_at, input_tokens,
                output_tokens, cost_usd, count(*) OVER () AS total
         FROM running
         ORDER BY claimed_at, task_id
         LIMIT $1",
    )
    .bind(i64::try_from(MAX_LIVE_ATTEMPTS).unwrap_or(i64::MAX))
    .fetch_all(&mut *transaction)
    .await?;
    let queues: Vec<QueueRow> = sqlx::query_as(
        "SELECT project_id, repository_id, count(*) AS waiting, min(since) AS oldest_since,
                sum(count(*)) OVER ()::bigint AS total
         FROM waiting_now
         GROUP BY project_id, repository_id
         ORDER BY waiting DESC, oldest_since, repository_id
         LIMIT $1",
    )
    .bind(i64::try_from(MAX_LIVE_QUEUES).unwrap_or(i64::MAX))
    .fetch_all(&mut *transaction)
    .await?;
    let slots: SlotsRow = sqlx::query_as(
        "SELECT count(DISTINCT host_id) AS hosts,
                count(*) FILTER (WHERE state = 'busy') AS busy,
                count(*) FILTER (WHERE state = 'idle') AS idle,
                count(*) FILTER (WHERE state = 'stale') AS stale
         FROM slots_now",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let first = minute(now) - TimeDelta::minutes(LIVE_RECENT_MINUTES - 1);
    let minutes: Vec<MinuteRow> = sqlx::query_as(
        "WITH claims AS (
             SELECT date_trunc('minute', claimed_at, 'UTC') AS minute, count(*) AS claimed
             FROM attempts WHERE claimed_at >= $1 GROUP BY 1
         ), endings AS (
             SELECT date_trunc('minute', ended_at, 'UTC') AS minute, count(*) AS ended,
                    count(*) FILTER (WHERE outcome = 'integrated') AS integrated
             FROM attempts WHERE ended_at >= $1 GROUP BY 1
         ), spending AS (
             SELECT date_trunc('minute', at, 'UTC') AS minute,
                    COALESCE(sum(cost_usd), 0)::float8 AS cost_usd
             FROM usage WHERE at >= $1 GROUP BY 1
         )
         SELECT minute, COALESCE(claims.claimed, 0) AS claimed,
                COALESCE(endings.ended, 0) AS ended,
                COALESCE(endings.integrated, 0) AS integrated,
                COALESCE(spending.cost_usd, 0)::float8 AS cost_usd
         FROM claims
         FULL JOIN endings USING (minute)
         FULL JOIN spending USING (minute)",
    )
    .bind(first)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.rollback().await?;

    let silent_before = now - TimeDelta::seconds(SILENT_ATTEMPT_SECONDS);
    let running_total = running.first().map_or(0, |row| row.total);
    let running = running
        .into_iter()
        .map(|row| LiveAttempt {
            task_id: TaskId(row.task_id),
            lease_epoch: row.lease_epoch,
            project_id: row.project_id.map(ProjectId),
            repository_id: row.repository_id.map(RepositoryId),
            agent_id: row.agent_id.map(AgentId),
            harness: row.harness,
            model: row.model,
            attempt: row.attempt,
            silent: row.last_renewed_at.unwrap_or(row.claimed_at) < silent_before,
            claimed_at: row.claimed_at,
            last_renewed_at: row.last_renewed_at,
            phase: row.phase.and_then(|phase| {
                serde_json::from_value::<AttemptPhase>(serde_json::Value::String(phase)).ok()
            }),
            phase_started_at: row.phase_started_at,
            input_tokens: count(row.input_tokens),
            output_tokens: count(row.output_tokens),
            cost_usd: row.cost_usd,
        })
        .collect();
    let waiting_total = queues.first().map_or(0, |row| row.total);
    let queues = queues
        .into_iter()
        .map(|row| LiveQueue {
            project_id: ProjectId(row.project_id),
            repository_id: RepositoryId(row.repository_id),
            waiting: count(row.waiting),
            oldest_since: row.oldest_since,
        })
        .collect();
    let mut by_minute: BTreeMap<DateTime<Utc>, LiveMinute> = (0..LIVE_RECENT_MINUTES)
        .map(|offset| {
            let start = first + TimeDelta::minutes(offset);
            (
                start,
                LiveMinute {
                    minute: start,
                    claimed: 0,
                    ended: 0,
                    integrated: 0,
                    cost_usd: 0.0,
                },
            )
        })
        .collect();
    for row in minutes {
        if let Some(entry) = by_minute.get_mut(&row.minute) {
            entry.claimed = count(row.claimed);
            entry.ended = count(row.ended);
            entry.integrated = count(row.integrated);
            entry.cost_usd = row.cost_usd;
        }
    }
    Ok(LiveSnapshot {
        at: now,
        running,
        running_total: count(running_total),
        queues,
        waiting_total: count(waiting_total),
        slots: LiveSlots {
            hosts: count(slots.hosts),
            busy: count(slots.busy),
            idle: count(slots.idle),
            stale: count(slots.stale),
        },
        recent: by_minute.into_values().collect(),
        alerts,
        freshness,
    })
}

/// The start of the minute `at` falls in.
fn minute(at: DateTime<Utc>) -> DateTime<Utc> {
    at.duration_trunc(TimeDelta::minutes(1)).unwrap_or(at)
}

fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn a_minute_starts_on_its_first_second() {
        let at = Utc.with_ymd_and_hms(2026, 12, 10, 9, 41, 37).unwrap();
        assert_eq!(
            minute(at),
            Utc.with_ymd_and_hms(2026, 12, 10, 9, 41, 0).unwrap()
        );
    }

    #[test]
    fn snapshots_taken_at_different_times_may_say_the_same() {
        let at = Utc.with_ymd_and_hms(2026, 12, 10, 9, 41, 37).unwrap();
        let snapshot = LiveSnapshot {
            at,
            running: Vec::new(),
            running_total: 0,
            queues: Vec::new(),
            waiting_total: 0,
            slots: LiveSlots::default(),
            recent: Vec::new(),
            alerts: Vec::new(),
            freshness: magentos_contracts::Freshness {
                as_of: None,
                lag_seconds: None,
            },
        };
        let later = LiveSnapshot {
            at: at + TimeDelta::seconds(5),
            ..snapshot.clone()
        };
        assert!(same(&snapshot, &later));
        let busier = LiveSnapshot {
            waiting_total: 1,
            ..later
        };
        assert!(!same(&snapshot, &busier));
    }
}
