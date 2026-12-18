//! What is going on now: the live snapshot of running attempts, the queue,
//! the slots, and the last minutes, within the caller's scope, and the
//! stream that pushes it when the facts change.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use chrono::{DateTime, SubsecRound, TimeDelta, Utc};
use common::{Ids, apply, apply_reports};
use futures_util::StreamExt;
use magentos_analytics::{AppState, Pipeline, auth::Scope, live, projections, router, runtime};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::{
    AttemptPhase, EventEnvelope, LiveSnapshot, ProjectId, RUNNER_HOST_AVAILABILITY_REPORTED,
    TASK_CLAIMED, TASK_LEASE_RENEWED,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Events numbered from `position`, each aggregate's in order.
struct History {
    position: i64,
    sequences: std::collections::HashMap<Uuid, i64>,
    prefix: Uuid,
}

impl History {
    fn new() -> Self {
        Self {
            position: 0,
            sequences: Default::default(),
            prefix: Uuid::new_v4(),
        }
    }

    fn event(
        &mut self,
        event_type: &str,
        kind: &str,
        id: Uuid,
        time: DateTime<Utc>,
        data: Value,
    ) -> EventEnvelope {
        self.position += 1;
        let sequence = self.sequences.entry(id).or_default();
        *sequence += 1;
        let mut event =
            EventEnvelope::new(self.position, event_type, kind, id, *sequence, time, data);
        event.id = format!("{}-{}", self.prefix, self.position);
        event
    }
}

/// A project whose task `ids.task` was claimed `claimed` ago and is still
/// held, and whose second task waits; returns the waiting task.
fn running(
    history: &mut History,
    ids: &Ids,
    now: DateTime<Utc>,
    claimed: i64,
) -> Vec<EventEnvelope> {
    let waiting = Uuid::new_v4();
    let ago = |minutes: i64| now - TimeDelta::minutes(minutes);
    let task = |id: Uuid, created: DateTime<Utc>| {
        json!({"id": id, "repository_id": ids.repository, "priority": 1,
               "created_at": created, "title": "work"})
    };
    vec![
        history.event(
            "io.magentos.project.created.v1",
            "project",
            ids.project,
            ago(60),
            json!({"id": ids.project, "name": "acme"}),
        ),
        history.event(
            "io.magentos.repository.created.v1",
            "repository",
            ids.repository,
            ago(60),
            json!({"id": ids.repository, "project_id": ids.project, "name": "api"}),
        ),
        history.event(
            "io.magentos.agent.created.v1",
            "agent",
            ids.agent,
            ago(60),
            json!({"id": ids.agent, "project_id": ids.project, "name": "runner",
                   "harness": "claude-code"}),
        ),
        history.event(
            "io.magentos.task.created.v1",
            "task",
            ids.task,
            ago(claimed + 1),
            task(ids.task, ago(claimed + 1)),
        ),
        history.event(
            "io.magentos.task.created.v1",
            "task",
            waiting,
            ago(2),
            task(waiting, ago(2)),
        ),
        history.event(
            TASK_CLAIMED,
            "task",
            ids.task,
            ago(claimed),
            json!({"task_id": ids.task, "agent_id": ids.agent, "lease_epoch": 1,
                   "expires_at": now + TimeDelta::minutes(10), "harness": "claude-code",
                   "model": "opus", "project_id": ids.project,
                   "repository_id": ids.repository, "attempt": 1}),
        ),
    ]
}

fn renewal(history: &mut History, ids: &Ids, at: DateTime<Utc>) -> EventEnvelope {
    history.event(
        TASK_LEASE_RENEWED,
        "task",
        ids.task,
        at,
        json!({"task_id": ids.task, "agent_id": ids.agent, "lease_epoch": 1,
               "expires_at": at + TimeDelta::minutes(10)}),
    )
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_snapshot_shows_what_runs_waits_and_works_now(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    magentos_analytics::pricing::install(&pool).await.unwrap();
    let now = Utc::now();
    let ids = Ids::new();
    let mut history = History::new();
    let mut events = running(&mut history, &ids, now, 5);
    events.push(renewal(&mut history, &ids, now - TimeDelta::minutes(1)));
    events.push(history.event(
        RUNNER_HOST_AVAILABILITY_REPORTED,
        "runner_host",
        Uuid::new_v4(),
        now - TimeDelta::minutes(5),
        json!({"host_id": Uuid::new_v4(), "agent_id": ids.agent,
               "reported_at": now - TimeDelta::minutes(5),
               "slots": [{"agent_id": ids.agent, "project_id": ids.project,
                          "task_id": ids.task, "busy_until": now + TimeDelta::hours(1)}]}),
    ));
    apply(&pipeline, &events).await;
    let task = ids.task;
    apply_reports(
        &pipeline,
        &ids,
        &[
            json!({"id": Uuid::new_v4(), "type": "phase_started", "task_id": task,
                   "lease_epoch": 1, "phase": "clone",
                   "started_at": now - TimeDelta::minutes(5)}),
            json!({"id": Uuid::new_v4(), "type": "phase_started", "task_id": task,
                   "lease_epoch": 1, "phase": "harness",
                   "started_at": now - TimeDelta::minutes(3)}),
            json!({"id": Uuid::new_v4(), "type": "usage", "task_id": task, "lease_epoch": 1,
                   "model": "claude-opus-5-5", "input_tokens": 1000, "output_tokens": 200,
                   "cache_read_tokens": 5000, "at": now - TimeDelta::minutes(2)}),
        ],
    )
    .await;

    let snapshot = live::snapshot(&pool, Scope::Project(ProjectId(ids.project)), now)
        .await
        .unwrap();
    assert_eq!(snapshot.running_total, 1);
    let attempt = &snapshot.running[0];
    assert_eq!(attempt.task_id.0, ids.task);
    assert_eq!(
        attempt.phase,
        Some(AttemptPhase::Harness),
        "the latest start"
    );
    assert!(attempt.last_renewed_at.is_some());
    assert!(!attempt.silent, "renewed a minute ago");
    assert_eq!(attempt.input_tokens, 6000, "cache reads are input too");
    assert_eq!(attempt.output_tokens, 200);
    assert!(attempt.cost_usd.is_some_and(|cost| cost > 0.0));
    assert_eq!(snapshot.waiting_total, 1, "the second task waits");
    assert_eq!(snapshot.queues[0].repository_id.0, ids.repository);
    assert_eq!(snapshot.slots.busy, 1);
    assert_eq!(snapshot.slots.hosts, 1);
    assert_eq!(snapshot.recent.len(), 15, "every minute, quiet ones too");
    assert_eq!(
        snapshot
            .recent
            .iter()
            .map(|minute| minute.claimed)
            .sum::<u64>(),
        1
    );
    assert!(snapshot.recent.iter().any(|minute| minute.cost_usd > 0.0));

    let elsewhere = live::snapshot(&pool, Scope::Project(ProjectId(Uuid::new_v4())), now)
        .await
        .unwrap();
    assert_eq!(elsewhere.running_total, 0, "another project sees nothing");
    assert_eq!(elsewhere.waiting_total, 0);
    assert_eq!(elsewhere.slots.busy, 0);
    let everything = live::snapshot(&pool, Scope::Deployment, now).await.unwrap();
    assert_eq!(everything.running_total, 1);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_attempt_without_a_recent_renewal_is_silent(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    let now = Utc::now();
    let ids = Ids::new();
    let mut history = History::new();
    apply(&pipeline, &running(&mut history, &ids, now, 30)).await;

    let snapshot = live::snapshot(&pool, Scope::Deployment, now).await.unwrap();
    assert!(
        snapshot.running[0].silent,
        "claimed 30 minutes ago, never renewed"
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn the_newest_renewal_counts_in_any_order_and_after_a_rebuild(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    // PostgreSQL keeps microseconds.
    let now = Utc::now().trunc_subsecs(0);
    let ids = Ids::new();
    let mut history = History::new();
    let events = running(&mut history, &ids, now, 10);
    let older = renewal(&mut history, &ids, now - TimeDelta::minutes(8));
    let newer = renewal(&mut history, &ids, now - TimeDelta::minutes(2));
    apply(&pipeline, &events).await;
    // The newer first: the older one changes nothing.
    apply(&pipeline, &[newer.clone(), older]).await;

    let renewed = || async {
        sqlx::query_scalar::<_, DateTime<Utc>>(
            "SELECT renewed_at FROM fact_attempt_renewal WHERE task_id = $1",
        )
        .bind(ids.task)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let expected = newer.time;
    assert_eq!(renewed().await, expected);

    let attempts = projections()
        .into_iter()
        .find(|projection| projection.name() == "attempts")
        .unwrap();
    runtime::rebuild(&pool, attempts.as_ref()).await.unwrap();
    assert_eq!(renewed().await, expected, "a replay gives the same row");
}

/// The next `analytics.live` event's snapshot, waiting `patience` at most.
async fn next_snapshot(
    body: &mut (impl futures_util::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Unpin),
    buffer: &mut String,
    patience: Duration,
) -> LiveSnapshot {
    tokio::time::timeout(patience, async {
        loop {
            if let Some(end) = buffer.find("\n\n") {
                let frame: String = buffer.drain(..end + 2).collect();
                let data: String = frame
                    .lines()
                    .filter_map(|line| line.strip_prefix("data:"))
                    .map(str::trim_start)
                    .collect();
                if frame.contains("event: io.magentos.analytics.live.v1") {
                    return serde_json::from_str(&data).unwrap();
                }
                continue;
            }
            let chunk = body.next().await.unwrap().unwrap();
            buffer.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    })
    .await
    .expect("a snapshot in time")
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn the_stream_pushes_a_snapshot_when_an_event_is_applied(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let ids = Ids::new();
    let token = issuer.agent_token(ids.agent, ProjectId(ids.project));
    let request = Request::get("/analytics/v1/live")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    assert!(
        response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let mut body = response.into_body().into_data_stream();
    let mut buffer = String::new();

    let first = next_snapshot(&mut body, &mut buffer, Duration::from_secs(5)).await;
    assert_eq!(first.running_total, 0, "nothing yet");

    let pipeline = Pipeline::new(pool.clone(), projections());
    let mut history = History::new();
    apply(&pipeline, &running(&mut history, &ids, Utc::now(), 1)).await;
    // Pushed on the notification, well before the 15 s re-read.
    let next = next_snapshot(&mut body, &mut buffer, Duration::from_secs(5)).await;
    assert_eq!(next.running_total, 1);
    assert_eq!(next.waiting_total, 1);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn members_may_not_follow_the_live_stream(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let token = issuer.user_token(Uuid::new_v4());
    let request = Request::get("/analytics/v1/live")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
