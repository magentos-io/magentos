//! The JetStream consumer against a real NATS server: what is published is
//! applied once, what cannot be read is set aside without blocking the
//! stream, and what fails on the database is delivered again.
//!
//! Runs only when `MAGENTOS_TEST_NATS_URL` names a server with JetStream,
//! such as `nats://127.0.0.1:4222` from Compose; otherwise each test passes
//! without checking anything. It publishes to the events stream, creating it
//! as the worker would, and reads with a durable consumer of its own, deleted
//! after.

use crate::common;

use std::{future::Future, time::Duration};

use async_nats::jetstream::{self, Context, stream};
use common::{Ids, lifecycle};
use magentos_analytics::{Pipeline, config::EventSettings, projections, sources::nats::consume};
use magentos_contracts::{EVENT_SUBJECTS, EventEnvelope};
use sqlx::PgPool;
use tokio::{sync::watch, task::JoinHandle};
use uuid::Uuid;

const STREAM: &str = "MAGENTOS_EVENTS";

/// The bus, with the events stream, when the tests may use one.
async fn bus() -> Option<(String, Context)> {
    let url = std::env::var("MAGENTOS_TEST_NATS_URL").ok()?;
    let bus = jetstream::new(async_nats::connect(&url).await.unwrap());
    bus.get_or_create_stream(stream::Config {
        name: STREAM.to_owned(),
        subjects: vec![EVENT_SUBJECTS.to_owned()],
        ..Default::default()
    })
    .await
    .unwrap();
    Some((url, bus))
}

/// One task's life, under ids no other reader of the stream uses.
fn events(ids: &Ids) -> Vec<EventEnvelope> {
    lifecycle(ids)
        .into_iter()
        .map(|mut event| {
            event.id = format!("test-{}-{}", ids.task, event.id);
            event
        })
        .collect()
}

async fn publish(bus: &Context, subject: &str, payload: Vec<u8>) {
    bus.publish(subject.to_owned(), payload.into())
        .await
        .unwrap()
        .await
        .unwrap();
}

async fn publish_all(bus: &Context, events: &[EventEnvelope]) {
    for event in events {
        publish(bus, &event.event_type, serde_json::to_vec(event).unwrap()).await;
    }
}

/// A consumer of its own, reading into `pool`.
struct Running {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

fn start(pool: &PgPool, url: &str, consumer: &str) -> Running {
    let (stop, stopped) = watch::channel(false);
    let settings = EventSettings {
        url: url.to_owned(),
        stream: STREAM.to_owned(),
        consumer: consumer.to_owned(),
    };
    let pipeline = Pipeline::new(pool.clone(), projections());
    Running {
        stop,
        task: tokio::spawn(consume(pipeline, settings, stopped)),
    }
}

impl Running {
    async fn stop(self) {
        self.stop.send(true).unwrap();
        self.task.await.unwrap();
    }
}

async fn delete(bus: &Context, consumer: &str) {
    bus.get_stream(STREAM)
        .await
        .unwrap()
        .delete_consumer(consumer)
        .await
        .unwrap();
}

/// Waits up to `seconds` for `check` to hold.
async fn eventually<F, Fut>(seconds: u64, mut check: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..seconds * 10 {
        if check().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

async fn count(pool: &PgPool, sql: &str, id: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn consumer_name() -> String {
    format!("test-analytics-{}", Uuid::new_v4().simple())
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn published_events_become_facts_once(pool: PgPool) {
    let Some((url, bus)) = bus().await else {
        return;
    };
    let ids = Ids::new();
    let events = events(&ids);
    let consumer = consumer_name();
    publish_all(&bus, &events[..7]).await;

    let running = start(&pool, &url, &consumer);
    let attempts = "SELECT count(*) FROM fact_attempt WHERE task_id = $1";
    let first = eventually(30, || async { count(&pool, attempts, ids.task).await == 2 }).await;
    running.stop().await;
    assert!(
        first,
        "the attempts published before the start were not recorded"
    );

    // The rest arrives while the consumer is away, with a repeat of the
    // first claim; the same durable consumer resumes where it stopped.
    publish_all(&bus, &events[7..]).await;
    publish_all(&bus, &events[4..5]).await;
    let running = start(&pool, &url, &consumer);
    let integrated =
        "SELECT count(*) FROM fact_attempt WHERE task_id = $1 AND outcome = 'integrated'";
    let resumed = eventually(30, || async {
        count(&pool, integrated, ids.task).await == 1
    })
    .await;
    running.stop().await;
    delete(&bus, &consumer).await;

    assert!(resumed, "the events published while away were not recorded");
    let recorded = "SELECT count(*) FROM raw_events WHERE id LIKE 'test-' || $1 || '-%'";
    assert_eq!(
        count(&pool, recorded, ids.task).await,
        i64::try_from(events.len()).unwrap(),
        "every event once, the repeat included"
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_unreadable_message_is_set_aside_without_blocking(pool: PgPool) {
    let Some((url, bus)) = bus().await else {
        return;
    };
    let ids = Ids::new();
    let marker = format!("io.magentos.test{}.garbage.v1", ids.task.simple());
    publish(&bus, &marker, b"{not a cloud event".to_vec()).await;
    publish_all(&bus, &events(&ids)[..5]).await;
    let consumer = consumer_name();

    let running = start(&pool, &url, &consumer);
    let claimed = "SELECT count(*) FROM fact_attempt WHERE task_id = $1";
    let applied = eventually(30, || async { count(&pool, claimed, ids.task).await == 1 }).await;
    let aside = "SELECT count(*) FROM dead_events WHERE id LIKE $1::text || ':%'";
    let dead: i64 = sqlx::query_scalar(aside)
        .bind(&marker)
        .fetch_one(&pool)
        .await
        .unwrap();
    running.stop().await;
    delete(&bus, &consumer).await;

    assert!(
        applied,
        "the events after the unreadable one were not applied"
    );
    assert_eq!(dead, 1, "the unreadable message is kept once");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_event_the_database_refuses_is_delivered_again(pool: PgPool) {
    let Some((url, bus)) = bus().await else {
        return;
    };
    let ids = Ids::new();
    let consumer = consumer_name();
    // The database fails every write until the table is back.
    sqlx::query("ALTER TABLE raw_events RENAME TO raw_events_away")
        .execute(&pool)
        .await
        .unwrap();
    publish_all(&bus, &events(&ids)[..5]).await;
    let running = start(&pool, &url, &consumer);
    tokio::time::sleep(Duration::from_secs(2)).await;
    sqlx::query("ALTER TABLE raw_events_away RENAME TO raw_events")
        .execute(&pool)
        .await
        .unwrap();

    let claimed = "SELECT count(*) FROM fact_attempt WHERE task_id = $1";
    let recovered = eventually(30, || async { count(&pool, claimed, ids.task).await == 1 }).await;
    running.stop().await;
    delete(&bus, &consumer).await;

    assert!(recovered, "the refused event was never delivered again");
    // Other tests publish to the same stream: only this one's events count.
    let dead = count(
        &pool,
        "SELECT count(*) FROM dead_events WHERE id LIKE 'test-' || $1 || '-%'",
        ids.task,
    )
    .await;
    assert_eq!(dead, 0, "a database failure is retried, not set aside");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn the_outbox_reaches_the_stream_once(pool: PgPool) {
    let Some((_, bus)) = bus().await else {
        return;
    };
    common::two_projects(&pool).await;
    assert_eq!(
        magentos_analytics::estimates::publish_updates(&pool)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        magentos_analytics::outbox::publish_batch(&pool, &bus)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        magentos_analytics::outbox::publish_batch(&pool, &bus)
            .await
            .unwrap(),
        0,
        "what was published is marked"
    );

    let project: Uuid =
        sqlx::query_scalar("SELECT aggregate_id FROM outbox ORDER BY position DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    let stream = bus.get_stream(STREAM).await.unwrap();
    let message = stream
        .get_last_raw_message_by_subject(magentos_contracts::ESTIMATES_UPDATED)
        .await
        .unwrap();
    let event: EventEnvelope = serde_json::from_slice(&message.payload).unwrap();
    assert_eq!(event.source, magentos_contracts::ANALYTICS_EVENT_SOURCE);
    assert_eq!(event.aggregateid, project);
    assert_eq!(event.data["project_id"], serde_json::json!(project));
}
