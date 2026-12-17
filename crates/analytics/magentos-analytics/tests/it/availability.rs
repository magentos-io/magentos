//! Runner hosts' availability reports: one reported fact per slot, each
//! visible only in its agent's project.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use common::{at, two_projects};
use magentos_analytics::{
    Pipeline,
    auth::Scope,
    engine::{PostgresEngine, QueryEngine},
    projections,
    semantic::{Catalog, compile},
};
use magentos_contracts::{
    AnalyticsName, EventEnvelope, MetricQuery, ProjectId, RUNNER_HOST_AVAILABILITY_REPORTED,
    TaskId, TimeRange, Trust,
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

/// A report of host `host` with a busy slot of `busy` and an idle one of
/// `idle`, each `(agent, project)`.
fn report(host: Uuid, sequence: i64, busy: (Uuid, Uuid), idle: (Uuid, Uuid)) -> EventEnvelope {
    EventEnvelope::new(
        10_000 + sequence,
        RUNNER_HOST_AVAILABILITY_REPORTED,
        "runner_host",
        host,
        sequence,
        at(30),
        json!({
            "host_id": host,
            "agent_id": busy.0,
            "reported_at": at(30),
            "slots": [
                {"agent_id": busy.0, "project_id": busy.1, "task_id": TaskId(Uuid::new_v4()),
                 "busy_until": at(90)},
                {"agent_id": idle.0, "project_id": idle.1},
            ],
            "free_capacity": {"memory": "6gib"},
        }),
    )
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn each_slot_is_a_reported_fact_of_its_agents_project(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    let pipeline = Pipeline::new(pool.clone(), projections());
    let host = Uuid::new_v4();
    let event = report(
        host,
        1,
        (first.agent, first.project),
        (second.agent, second.project),
    );
    pipeline
        .apply(event.clone(), Trust::Observed)
        .await
        .unwrap();
    pipeline.apply(event, Trust::Observed).await.unwrap();

    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT state, trust FROM fact_availability ORDER BY state")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [
            ("busy".to_owned(), "reported".to_owned()),
            ("idle".to_owned(), "reported".to_owned())
        ],
        "one row per slot, once per report"
    );

    let catalog = Catalog::built_in();
    let engine = PostgresEngine::new(pool);
    let query = MetricQuery {
        metrics: vec![AnalyticsName::new("slot.busy_share").unwrap()],
        group_by: vec![AnalyticsName::new("project").unwrap()],
        filters: Vec::new(),
        time: TimeRange {
            from: at(0),
            to: at(24 * 60),
            grain: None,
        },
        limit: None,
    };
    for (ids, share) in [(&first, 1.0), (&second, 0.0)] {
        let scope = Scope::Project(ProjectId(ids.project));
        let compiled = compile(&catalog, &query, scope, 1000).unwrap();
        let result = engine.run(&compiled, scope, 1000).await.unwrap();
        assert_eq!(result.rows.len(), 1, "only the project's own slot");
        assert_eq!(result.rows[0][1], json!(share), "{:?}", result.rows[0]);
    }
}
