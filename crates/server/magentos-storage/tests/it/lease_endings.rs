//! How leases end: a lapse is recorded once, by the sweep or by the claim that
//! takes the task over, and never for a lease that ended otherwise.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{agent, project, store, task};
use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, ReleaseTaskRequest, TaskId, TaskLeaseExpired,
};
use magentos_storage::Store;
use serde_json::Value;
use sqlx::PgPool;

async fn claim(store: &Store, task_id: TaskId, agent: AgentPrincipal, key: &str) -> i64 {
    store
        .claim_task(task_id, agent, ClaimTaskRequest::default(), key)
        .await
        .unwrap()
        .lease_epoch
}

/// Moves the task's lease into the past, as if its holder stopped renewing.
async fn lapse(pool: &PgPool, task_id: TaskId) {
    sqlx::query(
        "UPDATE leases SET expires_at = now() - interval '1 minute' WHERE resource_id = $1",
    )
    .bind(task_id.0)
    .execute(pool)
    .await
    .unwrap();
}

/// The task's events of `event_type`, in order.
async fn events(pool: &PgPool, task_id: TaskId, event_type: &str) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT payload FROM events WHERE aggregate_id = $1 AND event_type = $2 ORDER BY sequence",
    )
    .bind(task_id.0)
    .bind(event_type)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn ending(pool: &PgPool, task_id: TaskId) -> Option<String> {
    sqlx::query_scalar("SELECT ending FROM leases WHERE resource_id = $1")
        .bind(task_id.0)
        .fetch_one(pool)
        .await
        .unwrap()
}

const EXPIRED: &str = "io.magentos.task.lease_expired.v1";

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_sweep_records_a_lapsed_lease_once(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "acme").await;
    let task_id = task(&store, project_id, "one").await;
    let runner = agent(&store, project_id, "runner").await;
    let epoch = claim(&store, task_id, runner, "claim").await;

    assert_eq!(
        store.record_lapsed_leases(10).await.unwrap(),
        0,
        "a live lease has not lapsed"
    );
    lapse(&pool, task_id).await;
    assert_eq!(store.record_lapsed_leases(10).await.unwrap(), 1);
    assert_eq!(store.record_lapsed_leases(10).await.unwrap(), 0);

    let recorded = events(&pool, task_id, EXPIRED).await;
    assert_eq!(recorded.len(), 1);
    let expired: TaskLeaseExpired = serde_json::from_value(recorded[0].clone()).unwrap();
    assert_eq!(expired.task_id, task_id);
    assert_eq!(expired.agent_id, runner.agent_id);
    assert_eq!(expired.lease_epoch, epoch);
    assert_eq!(ending(&pool, task_id).await.as_deref(), Some("expired"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_claim_over_a_lapsed_lease_records_the_lapse_first(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "acme").await;
    let task_id = task(&store, project_id, "one").await;
    let first = agent(&store, project_id, "first").await;
    let second = agent(&store, project_id, "second").await;
    claim(&store, task_id, first, "claim-1").await;
    lapse(&pool, task_id).await;

    let epoch = claim(&store, task_id, second, "claim-2").await;

    let types: Vec<String> = sqlx::query_scalar(
        "SELECT event_type FROM events WHERE aggregate_id = $1 ORDER BY sequence",
    )
    .bind(task_id.0)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        types[types.len() - 2..],
        [EXPIRED, "io.magentos.task.claimed.v1"]
    );
    assert_eq!(events(&pool, task_id, EXPIRED).await[0]["lease_epoch"], 1);
    assert_eq!(epoch, 2);
    assert_eq!(ending(&pool, task_id).await, None, "the new lease is open");
    assert_eq!(store.record_lapsed_leases(10).await.unwrap(), 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_lease_that_ended_otherwise_never_lapses(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "acme").await;
    let released = task(&store, project_id, "released").await;
    let proposed = task(&store, project_id, "proposed").await;
    let runner = agent(&store, project_id, "runner").await;
    let epoch = claim(&store, released, runner, "claim-1").await;
    store
        .release_task(
            released,
            runner,
            ReleaseTaskRequest { lease_epoch: epoch },
            "release",
        )
        .await
        .unwrap();
    // A lease kept past its proposal lapses while the change is reviewed:
    // the attempt ended with the proposal, not with the lapse.
    claim(&store, proposed, runner, "claim-2").await;
    sqlx::query("UPDATE tasks SET status = 'change_proposed' WHERE id = $1")
        .bind(proposed.0)
        .execute(&pool)
        .await
        .unwrap();
    lapse(&pool, released).await;
    lapse(&pool, proposed).await;

    assert_eq!(store.record_lapsed_leases(10).await.unwrap(), 0);
    assert_eq!(ending(&pool, released).await.as_deref(), Some("released"));
    assert!(events(&pool, released, EXPIRED).await.is_empty());
    assert!(events(&pool, proposed, EXPIRED).await.is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_schema_refuses_an_inconsistent_ending(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "acme").await;
    let task_id = task(&store, project_id, "one").await;
    let runner = agent(&store, project_id, "runner").await;
    claim(&store, task_id, runner, "claim").await;

    for assignment in [
        "ending = 'expired'",
        "ended_at = now()",
        "ended_at = now(), ending = 'vanished'",
    ] {
        let refused = sqlx::query(&format!(
            "UPDATE leases SET {assignment} WHERE resource_id = $1"
        ))
        .bind(task_id.0)
        .execute(&pool)
        .await;
        assert!(refused.is_err(), "{assignment}");
    }
}
