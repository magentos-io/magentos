//! The pipeline against a real PostgreSQL: every event is recorded once,
//! projected in the same transaction, and refused ones are kept aside.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use magentos_analytics::{
    Pipeline, Projection,
    pipeline::Applied,
    projection::ProjectionError,
    sources::nats::{Settlement, settle},
};
use magentos_contracts::{EventEnvelope, TASK_CLAIMED, Trust};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

/// Counts what it reads in a table of its own; refuses payloads without `ok`.
struct Counting;

#[async_trait]
impl Projection for Counting {
    fn name(&self) -> &'static str {
        "counting"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type.starts_with("io.magentos.test.")
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        if event.data.get("ok").is_none() {
            return Err(serde_json::from_str::<()>("not ok").unwrap_err().into());
        }
        sqlx::query("INSERT INTO counted (id) VALUES ($1)")
            .bind(&event.id)
            .execute(&mut **transaction)
            .await?;
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM counted")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}

async fn pipeline(pool: &PgPool) -> Pipeline {
    sqlx::query("CREATE TABLE counted (id TEXT NOT NULL)")
        .execute(pool)
        .await
        .unwrap();
    Pipeline::new(pool.clone(), vec![Arc::new(Counting)])
}

fn event(id: i64, event_type: &str, data: serde_json::Value) -> EventEnvelope {
    EventEnvelope::new(id, event_type, "test", Uuid::new_v4(), 1, Utc::now(), data)
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_event_is_recorded_and_projected_once(pool: PgPool) {
    let pipeline = pipeline(&pool).await;
    let happened = event(1, "io.magentos.test.happened.v1", json!({"ok": true}));

    assert_eq!(
        pipeline
            .apply(happened.clone(), Trust::Observed)
            .await
            .unwrap(),
        Applied::New
    );
    assert_eq!(
        pipeline.apply(happened, Trust::Observed).await.unwrap(),
        Applied::Repeat
    );

    assert_eq!(count(&pool, "SELECT count(*) FROM raw_events").await, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM counted").await, 1);
    let trust: String = sqlx::query_scalar("SELECT trust FROM raw_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(trust, "observed");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_refused_event_is_kept_aside_and_leaves_no_fact(pool: PgPool) {
    let pipeline = pipeline(&pool).await;

    // Its contract refuses it.
    let malformed = event(1, TASK_CLAIMED, json!({"task_id": 7}));
    // A projection finds its payload invalid.
    let rejected = event(2, "io.magentos.test.happened.v1", json!({}));
    for refused in [malformed, rejected] {
        assert_eq!(
            pipeline.apply(refused, Trust::Observed).await.unwrap(),
            Applied::DeadLettered
        );
    }

    assert_eq!(count(&pool, "SELECT count(*) FROM dead_events").await, 2);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM raw_events").await,
        0,
        "the half-applied event was rolled back"
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM counted").await, 0);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_message_that_is_not_a_cloud_event_is_acknowledged_and_kept(pool: PgPool) {
    let pipeline = pipeline(&pool).await;

    assert_eq!(
        settle(
            &pipeline,
            "io.magentos.test.happened.v1:EVENTS/1",
            b"{not json"
        )
        .await,
        Settlement::Ack
    );
    let good =
        serde_json::to_vec(&event(3, "io.magentos.test.happened.v1", json!({"ok": 1}))).unwrap();
    assert_eq!(
        settle(&pipeline, "io.magentos.test.happened.v1:EVENTS/2", &good).await,
        Settlement::Ack
    );

    // Delivered again, it is kept once.
    assert_eq!(
        settle(
            &pipeline,
            "io.magentos.test.happened.v1:EVENTS/1",
            b"{not json"
        )
        .await,
        Settlement::Ack
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM dead_events").await, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM counted").await, 1);
}

/// Records the order in which it sees each aggregate's events.
struct InOrder;

#[async_trait]
impl Projection for InOrder {
    fn name(&self) -> &'static str {
        "in-order"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == "io.magentos.test.step.v1"
    }

    fn ordered(&self) -> bool {
        true
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        sqlx::query("INSERT INTO seen (sequence) VALUES ($1)")
            .bind(event.sequence)
            .execute(&mut **transaction)
            .await?;
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM seen")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_ordered_projection_waits_for_the_gap_to_fill(pool: PgPool) {
    sqlx::query(
        "CREATE TABLE seen (position BIGINT GENERATED ALWAYS AS IDENTITY, sequence BIGINT)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let pipeline = Pipeline::new(pool.clone(), vec![Arc::new(InOrder)]);
    let aggregate = Uuid::new_v4();
    let step = |sequence: i64| {
        EventEnvelope::new(
            sequence,
            "io.magentos.test.step.v1",
            "test",
            aggregate,
            sequence,
            Utc::now(),
            json!({}),
        )
    };
    let seen = || async {
        sqlx::query_scalar::<_, i64>("SELECT sequence FROM seen ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap()
    };

    for sequence in [3, 2] {
        pipeline
            .apply(step(sequence), Trust::Observed)
            .await
            .unwrap();
    }
    assert!(seen().await.is_empty(), "the first event has not arrived");

    pipeline.apply(step(1), Trust::Observed).await.unwrap();
    pipeline.apply(step(4), Trust::Observed).await.unwrap();
    assert_eq!(seen().await, [1, 2, 3, 4]);
}
