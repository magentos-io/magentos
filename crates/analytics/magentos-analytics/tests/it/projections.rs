//! The projections against a real PostgreSQL: the same events, in any order
//! and with repeats, give the same facts; a deletion erases; a rebuild
//! gives back what live ingestion built.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{Ids, apply, at, lifecycle};
use magentos_analytics::{Pipeline, projections, runtime};
use magentos_contracts::EventEnvelope;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Every derived row, in a stable order.
async fn facts(pool: &PgPool) -> Vec<Value> {
    let mut rows = Vec::new();
    for table in [
        "fact_attempt",
        "fact_change",
        "dim_project",
        "dim_repository",
        "dim_task",
        "dim_agent_version",
    ] {
        let mut table_rows: Vec<Value> = sqlx::query_scalar(&format!(
            "SELECT to_jsonb(row) - 'updated_at' FROM {table} row"
        ))
        .fetch_all(pool)
        .await
        .unwrap();
        table_rows.sort_by_key(ToString::to_string);
        rows.push(json!({ table: table_rows }));
    }
    rows
}

/// A deterministic shuffle, so a failing order can be replayed.
fn shuffled(events: &[EventEnvelope], seed: u64) -> Vec<EventEnvelope> {
    let mut events = events.to_vec();
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    for index in (1..events.len()).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let other = usize::try_from(state >> 33).unwrap() % (index + 1);
        events.swap(index, other);
    }
    events
}

/// An attempt's epoch, outcome, duration, and project.
type AttemptRow = (i64, Option<String>, Option<f64>, Option<Uuid>);

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_lifecycle_becomes_its_facts(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;

    let attempts: Vec<AttemptRow> = sqlx::query_as(
        "SELECT lease_epoch, outcome, duration_seconds, project_id FROM attempts ORDER BY lease_epoch",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        attempts,
        [
            (
                1,
                Some("expired".to_owned()),
                Some(15.0 * 60.0),
                Some(ids.project)
            ),
            (
                2,
                Some("integrated".to_owned()),
                Some(20.0 * 60.0),
                Some(ids.project)
            ),
        ]
    );
    let change: (Option<String>, Option<f64>, Option<Uuid>) =
        sqlx::query_as("SELECT status, integration_seconds, project_id FROM changes")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        change,
        (
            Some("integrated".to_owned()),
            Some(11.0 * 60.0),
            Some(ids.project)
        )
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn any_order_and_any_repeat_gives_the_same_facts(pool: PgPool) {
    let ids = Ids::new();
    let events = lifecycle(&ids);
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &events).await;
    let expected = facts(&pool).await;

    for seed in 0..40 {
        sqlx::query(
            "TRUNCATE raw_events, projection_positions, fact_attempt, fact_change, dim_project,
                      dim_repository, dim_task, dim_agent_version",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut order = shuffled(&events, seed);
        order.extend(shuffled(&events, seed + 1000).into_iter().take(5));
        apply(&pipeline, &order).await;
        assert_eq!(facts(&pool).await, expected, "seed {seed}");
    }
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_rebuild_gives_back_what_ingestion_built(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;
    let expected = facts(&pool).await;

    for projection in pipeline.projections() {
        runtime::rebuild(&pool, projection.as_ref()).await.unwrap();
    }

    assert_eq!(facts(&pool).await, expected);
    let versions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM projection_state WHERE status = 'live'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        usize::try_from(versions).unwrap(),
        pipeline.projections().len()
    );
    assert!(
        runtime::prepare(&pool, pipeline.projections())
            .await
            .unwrap()
            .is_empty(),
        "nothing is rebuilt while versions match"
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_deleted_agent_is_named_nowhere(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    let mut events = lifecycle(&ids);
    events.push(EventEnvelope::new(
        100,
        "io.magentos.resource.deleted.v1",
        "agent",
        ids.agent,
        2,
        at(50),
        json!({"resource": "agent", "id": ids.agent, "forced": false}),
    ));
    apply(&pipeline, &events).await;

    let needle = ids.agent.to_string();
    let mut leaks = Vec::new();
    for table in [
        "raw_events",
        "fact_attempt",
        "fact_change",
        "dim_agent_version",
        "projection_positions",
    ] {
        let found: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM {table} row WHERE to_jsonb(row)::text LIKE '%' || $1 || '%'"
        ))
        .bind(&needle)
        .fetch_one(&pool)
        .await
        .unwrap();
        if found > 0 {
            leaks.push(table);
        }
    }
    assert!(leaks.is_empty(), "the agent is still named in {leaks:?}");
    let names: i64 =
        sqlx::query_scalar("SELECT count(*) FROM raw_events WHERE data->>'name' = 'runner'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(names, 0, "its name is gone");
    let attempts: i64 = sqlx::query_scalar("SELECT count(DISTINCT agent_id) FROM fact_attempt")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(attempts, 1, "its attempts still group together");

    for projection in pipeline.projections() {
        runtime::rebuild(&pool, projection.as_ref()).await.unwrap();
    }
    let rebuilt: i64 = sqlx::query_scalar("SELECT count(*) FROM fact_attempt WHERE agent_id = $1")
        .bind(ids.agent)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rebuilt, 0, "a rebuild does not bring it back");
}
