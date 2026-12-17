//! The skill facts against a real PostgreSQL: a `delivered` event becomes one
//! row per skill, a redelivery changes nothing, and a delivery is related to
//! the outcome of the attempt it was made for.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{Ids, apply, at, lifecycle};
use magentos_analytics::{Pipeline, projections};
use magentos_contracts::EventEnvelope;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

fn delivered(position: i64, ids: &Ids, epoch: i64, version: i32) -> EventEnvelope {
    EventEnvelope::new(
        position,
        "io.magentos.skill.delivered.v1",
        "task",
        ids.task,
        position,
        at(30),
        json!({
            "task_id": ids.task,
            "lease_epoch": epoch,
            "skills": [
                {"skill_id": Uuid::from_u128(1), "name": "review", "version": version, "scope": "project"},
                {"skill_id": Uuid::from_u128(2), "name": "style", "version": 1, "scope": "agent"}
            ]
        }),
    )
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn deliveries_become_facts_once_and_meet_their_outcome(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;

    // The integrated attempt is the second; each event twice, in either order.
    let second = delivered(901, &ids, 2, 3);
    let first = delivered(902, &ids, 1, 2);
    apply(&pipeline, &[first.clone(), second.clone(), second, first]).await;

    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM fact_skill_delivery")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 4, "two skills in each of two deliveries");

    let outcomes: Vec<(String, i32, Option<String>)> = sqlx::query_as(
        "SELECT skill, version, outcome FROM skill_deliveries WHERE skill = 'review'
         ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    // Version 2 went to the lapsed attempt, version 3 to the integrated one.
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0].2.as_deref(), Some("expired"));
    assert_eq!(outcomes[1].2.as_deref(), Some("integrated"));
}
