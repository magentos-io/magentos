//! The guardrail facts against a real PostgreSQL: an `evaluated` event
//! becomes one evaluation and one row per node, a redelivery or another
//! order changes nothing, and the metrics count what the nodes found.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{Ids, apply, at, lifecycle};
use magentos_analytics::{Pipeline, projections};
use magentos_contracts::EventEnvelope;
use serde_json::{Value, json};
use sqlx::PgPool;

fn evaluated(
    position: i64,
    ids: &Ids,
    minute: i64,
    verdict: Value,
    nodes: [&str; 3],
) -> EventEnvelope {
    EventEnvelope::new(
        position,
        "io.magentos.guardrail.evaluated.v1",
        "task",
        ids.task,
        position,
        at(minute),
        json!({
            "task_id": ids.task,
            "moment": "propose",
            "versions": [{"scope": "project", "scope_id": ids.project, "version": 1}],
            "decision": {
                "verdict": verdict,
                "rules": [{
                    "name": "protect-infra", "evaluated": true, "applied": true,
                    "nodes": [
                        {"path": "when", "kind": "all", "result": nodes[0]},
                        {"path": "when.of[0]", "kind": "path_matches", "result": nodes[1]},
                        {"path": "when.of[1]", "kind": "actor_kind", "result": nodes[2]}
                    ]
                }]
            }
        }),
    )
}

async fn rows(pool: &PgPool) -> (i64, i64) {
    let evaluations = sqlx::query_scalar("SELECT count(*) FROM fact_guardrail_evaluation")
        .fetch_one(pool)
        .await
        .unwrap();
    let nodes = sqlx::query_scalar("SELECT count(*) FROM fact_guardrail_node")
        .fetch_one(pool)
        .await
        .unwrap();
    (evaluations, nodes)
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn evaluations_become_facts_once_whatever_the_order(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;

    let deny = evaluated(
        901,
        &ids,
        10,
        json!({"type": "deny", "guardrails": ["protect-infra"]}),
        ["matched", "matched", "matched"],
    );
    let allow = evaluated(
        902,
        &ids,
        20,
        json!({"type": "allow"}),
        ["not_matched", "not_matched", "skipped"],
    );
    // Out of order, and each twice.
    apply(&pipeline, &[allow.clone(), deny.clone(), allow, deny]).await;
    assert_eq!(rows(&pool).await, (2, 6));

    let matched: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM guardrail_nodes
         WHERE guardrail = 'protect-infra' AND node_path = 'when.of[0]' AND result = 'matched'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(matched, 1, "the path node held once in two judgements");

    let denied: i64 =
        sqlx::query_scalar("SELECT count(*) FROM guardrail_evaluations WHERE verdict = 'deny'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(denied, 1);
}
