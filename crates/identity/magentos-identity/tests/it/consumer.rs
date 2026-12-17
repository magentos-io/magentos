//! The JetStream consumer against a real NATS server.
//!
//! Runs only when `MAGENTOS_TEST_NATS_URL` names a server with JetStream,
//! such as `nats://127.0.0.1:4222` from Compose; otherwise it passes without
//! checking anything. It publishes to the events stream, creating it as the
//! worker would, and reads with a durable consumer of its own, deleted after.

use std::time::Duration;

use async_nats::jetstream::{self, stream};
use chrono::Utc;
use magentos_contracts::{EVENT_SUBJECTS, EventEnvelope};
use magentos_identity::events::{self, EventSettings};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

const STREAM: &str = "MAGENTOS_EVENTS";

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_consumer_records_agents_published_on_the_stream(pool: PgPool) {
    let Ok(url) = std::env::var("MAGENTOS_TEST_NATS_URL") else {
        return;
    };
    let bus = jetstream::new(async_nats::connect(&url).await.unwrap());
    bus.get_or_create_stream(stream::Config {
        name: STREAM.to_owned(),
        subjects: vec![EVENT_SUBJECTS.to_owned()],
        ..Default::default()
    })
    .await
    .unwrap();

    let agent = Uuid::new_v4();
    let mut envelope = EventEnvelope::new(
        1,
        "io.magentos.agent.created.v1",
        "agent",
        agent,
        1,
        Utc::now(),
        json!({ "id": agent, "project_id": Uuid::new_v4(), "disabled_at": null }),
    );
    // Never a control plane position, which another reader of this stream
    // would then skip as already consumed.
    envelope.id = format!("test-{agent}");
    bus.publish(
        "io.magentos.agent.created.v1",
        serde_json::to_vec(&envelope).unwrap().into(),
    )
    .await
    .unwrap()
    .await
    .unwrap();

    let consumer = format!("test-{}", Uuid::new_v4().simple());
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(events::consume(
        pool.clone(),
        EventSettings {
            url: url.clone(),
            stream: STREAM.to_owned(),
            consumer: consumer.clone(),
        },
        stopped,
    ));
    let mut known = false;
    for _ in 0..100 {
        known = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM known_agents WHERE agent_id = $1)")
            .bind(agent)
            .fetch_one(&pool)
            .await
            .unwrap();
        if known {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    stop.send(true).unwrap();
    running.await.unwrap();
    bus.get_stream(STREAM)
        .await
        .unwrap()
        .delete_consumer(&consumer)
        .await
        .unwrap();

    assert!(known, "the published agent was never recorded");
}

#[sqlx::test(migrator = "magentos_identity::MIGRATOR")]
async fn the_publisher_stores_the_outbox_on_the_stream_once(pool: PgPool) {
    let Ok(url) = std::env::var("MAGENTOS_TEST_NATS_URL") else {
        return;
    };
    let bus = jetstream::new(async_nats::connect(&url).await.unwrap());
    let stream = bus
        .get_or_create_stream(stream::Config {
            name: STREAM.to_owned(),
            subjects: vec![EVENT_SUBJECTS.to_owned()],
            ..Default::default()
        })
        .await
        .unwrap();
    // A type no consumer reads, so no other reader of the stream acts on it.
    let event_type = format!("io.magentos.test{}.published.v1", Uuid::new_v4().simple());
    let aggregate = Uuid::new_v4();
    // Every test database numbers its outbox from 1, and the message id is
    // `identity-<position>`: a position no earlier run used keeps JetStream
    // from dropping this message as a repeat within its duplicate window.
    let position = i64::from(rand::random::<u32>()) + 1_000_000;
    sqlx::query(
        "INSERT INTO outbox (position, event_type, aggregate_type, aggregate_id, sequence, payload)
         OVERRIDING SYSTEM VALUE
         VALUES ($3, $1, 'account', $2, 1, '{}')",
    )
    .bind(&event_type)
    .bind(aggregate)
    .bind(position)
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(
        magentos_identity::publish::publish_batch(&pool, &bus)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        magentos_identity::publish::publish_batch(&pool, &bus)
            .await
            .unwrap(),
        0
    );

    let published: bool =
        sqlx::query_scalar("SELECT published_at IS NOT NULL FROM outbox WHERE aggregate_id = $1")
            .bind(aggregate)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(published);
    let message = stream
        .get_last_raw_message_by_subject(&event_type)
        .await
        .unwrap();
    let envelope: EventEnvelope = serde_json::from_slice(&message.payload).unwrap();
    assert_eq!(envelope.source, magentos_contracts::IDENTITY_EVENT_SOURCE);
    assert_eq!(
        envelope.subject,
        format!("mrn:io.magentos:user:{aggregate}")
    );
}
