//! The projections against a real PostgreSQL: the same events, in any order
//! and with repeats, give the same facts; a deletion erases; a rebuild
//! gives back what live ingestion built.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use chrono::{DateTime, Duration, TimeZone, Utc};
use magentos_analytics::{Pipeline, projections, runtime};
use magentos_contracts::{
    AgentId, ChangeId, EventEnvelope, TASK_CHANGE_PROPOSED, TASK_CLAIMED, TASK_COMPLETED,
    TASK_LEASE_EXPIRED, TaskChangeEnded, TaskChangeProposed, TaskClaimed, TaskId, TaskLeaseExpired,
    Trust,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Ids {
    project: Uuid,
    repository: Uuid,
    task: Uuid,
    agent: Uuid,
    change: Uuid,
}

impl Ids {
    fn new() -> Self {
        Self {
            project: Uuid::new_v4(),
            repository: Uuid::new_v4(),
            task: Uuid::new_v4(),
            agent: Uuid::new_v4(),
            change: Uuid::new_v4(),
        }
    }
}

fn at(minute: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 2, 9, 0, 0).unwrap() + Duration::minutes(minute)
}

/// One task's life: a first attempt lapses, the second proposes a change
/// that is validated, approved, and integrated.
fn lifecycle(ids: &Ids) -> Vec<EventEnvelope> {
    let task = TaskId(ids.task);
    let agent = AgentId(ids.agent);
    let change = ChangeId(ids.change);
    let claimed = |epoch: i64| TaskClaimed {
        task_id: task,
        agent_id: agent,
        harness: Some("claude-code".to_owned()),
        model: Some("opus".to_owned()),
        lease_epoch: epoch,
        expires_at: at(60),
        repository_id: None,
        project_id: None,
        attempt: u32::try_from(epoch).ok(),
    };
    let mut position = 0;
    let mut sequences = std::collections::HashMap::<Uuid, i64>::new();
    let mut event = |event_type: &str, kind: &str, id: Uuid, minute: i64, data: Value| {
        position += 1;
        let sequence = sequences.entry(id).or_default();
        *sequence += 1;
        EventEnvelope::new(position, event_type, kind, id, *sequence, at(minute), data)
    };
    vec![
        event(
            "io.magentos.project.created.v1",
            "project",
            ids.project,
            0,
            json!({"id": ids.project, "name": "acme"}),
        ),
        event(
            "io.magentos.repository.created.v1",
            "repository",
            ids.repository,
            1,
            json!({"id": ids.repository, "project_id": ids.project, "name": "api"}),
        ),
        event(
            "io.magentos.agent.created.v1",
            "agent",
            ids.agent,
            1,
            json!({"id": ids.agent, "project_id": ids.project, "name": "runner", "harness": "claude-code"}),
        ),
        event(
            "io.magentos.task.created.v1",
            "task",
            ids.task,
            2,
            json!({
                "id": ids.task, "repository_id": ids.repository, "priority": 1,
                "created_at": at(2), "title": "fix the build",
            }),
        ),
        event(
            TASK_CLAIMED,
            "task",
            ids.task,
            3,
            serde_json::to_value(claimed(1)).unwrap(),
        ),
        event(
            TASK_LEASE_EXPIRED,
            "task",
            ids.task,
            20,
            serde_json::to_value(TaskLeaseExpired {
                task_id: task,
                agent_id: agent,
                lease_epoch: 1,
                expired_at: at(18),
            })
            .unwrap(),
        ),
        event(
            TASK_CLAIMED,
            "task",
            ids.task,
            21,
            serde_json::to_value(claimed(2)).unwrap(),
        ),
        event(
            TASK_CHANGE_PROPOSED,
            "task",
            ids.task,
            30,
            serde_json::to_value(TaskChangeProposed {
                task_id: task,
                change_id: change,
                agent_id: agent,
                lease_epoch: 2,
                result_sha: "a".repeat(40),
            })
            .unwrap(),
        ),
        event(
            "io.magentos.change.proposed.v1",
            "change",
            ids.change,
            30,
            json!({
                "id": ids.change, "task_id": ids.task, "proposed_by": ids.agent, "lease_epoch": 2,
                "agent_harness": "claude-code", "agent_model": "opus", "status": "proposed",
            }),
        ),
        event(
            "io.magentos.change.validating.v1",
            "change",
            ids.change,
            31,
            json!({"change_id": ids.change, "task_id": ids.task, "status": "validating"}),
        ),
        event(
            "io.magentos.change.validated.v1",
            "change",
            ids.change,
            35,
            json!({"change_id": ids.change, "task_id": ids.task, "status": "validated"}),
        ),
        event(
            "io.magentos.change.approved.v1",
            "change",
            ids.change,
            40,
            json!({"change_id": ids.change, "task_id": ids.task}),
        ),
        event(
            "io.magentos.change.integrated.v1",
            "change",
            ids.change,
            41,
            json!({"change_id": ids.change, "task_id": ids.task, "status": "integrated"}),
        ),
        event(
            TASK_COMPLETED,
            "task",
            ids.task,
            41,
            serde_json::to_value(TaskChangeEnded {
                change_id: change,
                task_id: task,
                status: "completed".to_owned(),
                reason: None,
                lease_epoch: Some(2),
            })
            .unwrap(),
        ),
    ]
}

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

async fn apply(pipeline: &Pipeline, events: &[EventEnvelope]) {
    for event in events {
        pipeline
            .apply(event.clone(), Trust::Observed)
            .await
            .unwrap();
    }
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
