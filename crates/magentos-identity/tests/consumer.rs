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

#[sqlx::test(migrations = "../../migrations/identity")]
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
