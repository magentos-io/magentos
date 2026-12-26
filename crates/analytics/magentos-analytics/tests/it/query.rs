//! Queries against a real PostgreSQL: answers, scope, budgets, and the SQL
//! each built-in metric compiles to.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use std::{collections::BTreeSet, fs, path::PathBuf};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use chrono::Duration;
use common::{at, two_projects};
use magentos_analytics::{
    AppState,
    auth::Scope,
    engine::{PostgresEngine, QueryEngine},
    router,
    semantic::{Catalog, compile},
};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::{AnalyticsName, MetricQuery, ProjectId, TimeGrain, TimeRange};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn post(app: &Router, token: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::post("/analytics/v1/query")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn ended_by_outcome() -> Value {
    json!({
        "metrics": ["attempt.ended", "attempt.success_rate"],
        "group_by": ["project", "outcome"],
        "time": {"from": at(-60), "to": at(24 * 60)},
    })
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_query_answers_metrics_by_dimensions(pool: PgPool) {
    let (first, _) = two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));

    let (status, body) = post(
        &app,
        &issuer.operator_token(),
        json!({
            "metrics": ["attempt.success_rate", "attempt.duration_p50", "change.throughput"],
            "filters": [{"dimension": "project", "op": "eq", "values": [first.project]}],
            "time": {"from": at(0), "to": at(24 * 60), "grain": "day"},
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let names: Vec<&str> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "time",
            "attempt.success_rate",
            "attempt.duration_p50",
            "change.throughput"
        ]
    );
    assert_eq!(
        body["rows"],
        json!([["2026-11-02T00:00:00Z", 0.5, 1050.0, 1.0]]),
        "one of two attempts integrated; durations of 15 and 20 minutes"
    );
    assert_eq!(body["truncated"], false);
    assert!(body["freshness"]["as_of"].is_string());
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_agent_reads_only_its_own_project(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));

    let (_, all) = post(&app, &issuer.operator_token(), ended_by_outcome()).await;
    assert_eq!(all["rows"].as_array().unwrap().len(), 4, "{all}");

    let agent = issuer.agent_token(first.agent, ProjectId(first.project));
    let (status, own) = post(&app, &agent, ended_by_outcome()).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    let projects: BTreeSet<&str> = own["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_str().unwrap())
        .collect();
    assert_eq!(
        projects,
        BTreeSet::from([first.project.to_string().as_str()])
    );

    // Filtering on another project finds nothing rather than its facts.
    let mut other = ended_by_outcome();
    other["filters"] = json!([{"dimension": "project", "op": "eq", "values": [second.project]}]);
    let (_, foreign) = post(&app, &agent, other).await;
    assert_eq!(foreign["rows"], json!([]));
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn row_level_security_holds_without_the_compiler(pool: PgPool) {
    let (first, _) = two_projects(&pool).await;
    let query: MetricQuery = serde_json::from_value(ended_by_outcome()).unwrap();
    // Compiled for the whole deployment, so the SQL carries no project.
    let compiled = compile(&Catalog::built_in(), &query, Scope::Deployment, 100).unwrap();
    let engine = PostgresEngine::new(pool);

    let result = engine
        .run(&compiled, Scope::Project(ProjectId(first.project)), 100)
        .await
        .unwrap();

    assert!(!result.rows.is_empty());
    for row in &result.rows {
        assert_eq!(row[0], json!(first.project.to_string()), "{row:?}");
    }
    let nobody = engine
        .run(&compiled, Scope::Project(ProjectId(Uuid::new_v4())), 100)
        .await
        .unwrap();
    assert!(nobody.rows.is_empty(), "{:?}", nobody.rows);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_query_names_only_what_exists_within_its_budget(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let token = issuer.operator_token();
    let range = json!({"from": at(0), "to": at(60)});

    for (body, expected) in [
        (
            json!({"metrics": ["nope.nothing"], "time": range}),
            "no metric",
        ),
        (
            json!({"metrics": ["change.throughput"], "group_by": ["outcome"], "time": range}),
            "no dimension outcome",
        ),
        (
            json!({"metrics": ["attempt.ended"], "time": {
                "from": at(0), "to": at(0) + Duration::days(365), "grain": "hour",
            }}),
            "buckets",
        ),
    ] {
        let (status, error) = post(&app, &token, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        assert_eq!(error["code"], "VALIDATION_FAILED");
        assert!(
            error["message"].as_str().unwrap().contains(expected),
            "{error}"
        );
    }
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn the_catalog_lists_every_metric(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let request = Request::get("/analytics/v1/metrics")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", issuer.operator_token()),
        )
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let catalog: Value = serde_json::from_slice(&bytes).unwrap();
    let rate = catalog["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|metric| metric["name"] == "attempt.success_rate")
        .unwrap();
    assert_eq!(rate["kind"], "ratio");
    assert!(
        rate["dimensions"]
            .as_array()
            .unwrap()
            .contains(&json!("outcome"))
    );
}

/// Writes the SQL every built-in metric compiles to into `tests/golden`, and
/// runs it. `cargo test` rewrites the files and CI fails when they differ
/// from what is committed, so a change to generated SQL is always reviewed.
#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn every_built_in_metric_compiles_and_runs(pool: PgPool) {
    let (first, _) = two_projects(&pool).await;
    // Points too, timed when the export is received.
    let point = magentos_contracts::ReportedPoint {
        name: "claude_code.token.usage".to_owned(),
        unit: "tokens".to_owned(),
        kind: magentos_contracts::PointKind::Sum,
        at: at(30),
        value: 1000.0,
        count: None,
        service: None,
        attributes: std::collections::BTreeMap::new(),
    };
    let points = magentos_analytics::otlp::envelope(
        first.agent,
        ProjectId(first.project),
        vec![point],
        at(30),
    );
    magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
        .apply(points, magentos_contracts::Trust::Reported)
        .await
        .unwrap();
    // And a runner host's availability.
    magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
        .apply(
            magentos_contracts::EventEnvelope::new(
                10_000,
                magentos_contracts::RUNNER_HOST_AVAILABILITY_REPORTED,
                "runner_host",
                uuid::Uuid::new_v4(),
                1,
                at(30),
                serde_json::json!({
                    "host_id": uuid::Uuid::new_v4(),
                    "agent_id": first.agent,
                    "reported_at": at(30),
                    "slots": [{"agent_id": first.agent, "project_id": first.project}],
                }),
            ),
            magentos_contracts::Trust::Observed,
        )
        .await
        .unwrap();
    // And a judgement by guardrails, which refused a change.
    magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
        .apply(
            magentos_contracts::EventEnvelope::new(
                10_001,
                magentos_contracts::GUARDRAIL_EVALUATED,
                "task",
                first.task,
                9_000,
                at(30),
                serde_json::json!({
                    "task_id": first.task,
                    "moment": "propose",
                    "versions": [],
                    "decision": {
                        "verdict": {"type": "deny", "guardrails": ["protect-infra"]},
                        "rules": [{
                            "name": "protect-infra", "evaluated": true, "applied": true,
                            "nodes": [{"path": "when", "kind": "path_matches", "result": "matched"}]
                        }]
                    }
                }),
            ),
            magentos_contracts::Trust::Observed,
        )
        .await
        .unwrap();
    // And what agents found: a test that passed and a review that asked for changes.
    for (id, sequence, event_type, data) in [
        (
            10_003,
            9_002,
            "io.magentos.change.test_recorded.v1",
            serde_json::json!({
                "change_id": uuid::Uuid::new_v4(), "task_id": first.task,
                "agent_id": first.agent, "commit_sha": "b".repeat(40),
                "isolation": "container", "done": true,
                "checks": [{"name": "fmt", "status": "passed"}, {"name": "test", "status": "passed"}],
            }),
        ),
        (
            10_004,
            9_003,
            "io.magentos.change.agent_reviewed.v1",
            serde_json::json!({
                "change_id": uuid::Uuid::new_v4(), "task_id": first.task,
                "agent_id": first.agent, "commit_sha": "b".repeat(40),
                "approved": false, "findings": ["divides by zero"],
            }),
        ),
    ] {
        magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
            .apply(
                magentos_contracts::EventEnvelope::new(
                    id,
                    event_type,
                    "change",
                    uuid::Uuid::new_v4(),
                    sequence,
                    at(30),
                    data,
                ),
                magentos_contracts::Trust::Observed,
            )
            .await
            .unwrap();
    }
    // And skills handed to the agent of the integrated attempt.
    magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
        .apply(
            magentos_contracts::EventEnvelope::new(
                10_002,
                magentos_contracts::SKILL_DELIVERED,
                "task",
                first.task,
                9_001,
                at(30),
                serde_json::json!({
                    "task_id": first.task,
                    "lease_epoch": 2,
                    "skills": [{
                        "skill_id": uuid::Uuid::new_v4(),
                        "name": "review",
                        "version": 1,
                        "scope": "project"
                    }]
                }),
            ),
            magentos_contracts::Trust::Observed,
        )
        .await
        .unwrap();
    // And a flow run of that task: started, stopped at a gate, finished.
    for (offset, (event_type, status)) in [
        (magentos_contracts::FLOW_STARTED, "running"),
        (magentos_contracts::FLOW_BLOCKED, "waiting_approval"),
        (magentos_contracts::FLOW_FINISHED, "completed"),
    ]
    .into_iter()
    .enumerate()
    {
        let run_id = uuid::Uuid::from_u128(77);
        magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
            .apply(
                magentos_contracts::EventEnvelope::new(
                    10_010 + offset as i64,
                    event_type,
                    "task",
                    first.task,
                    9_010 + offset as i64,
                    at(40 + offset as i64),
                    serde_json::json!({
                        "id": run_id,
                        "root_task_id": first.task,
                        "flow": "ship",
                        "flow_scope": null,
                        "flow_revision": 1,
                        "step": offset,
                        "step_id": "review",
                        "attempt": 1,
                        "status": status,
                        "current_task_id": null,
                        "created_at": at(40),
                        "updated_at": at(40 + offset as i64 * 10),
                    }),
                ),
                magentos_contracts::Trust::Observed,
            )
            .await
            .unwrap();
    }
    // And two refused splits of it: one for a missing permission, one for a cap.
    for (offset, kind) in ["forbidden", "limit"].into_iter().enumerate() {
        magentos_analytics::Pipeline::new(pool.clone(), magentos_analytics::projections())
            .apply(
                magentos_contracts::EventEnvelope::new(
                    10_020 + offset as i64,
                    magentos_contracts::TASK_SPLIT_REFUSED,
                    "task",
                    first.task,
                    9_020 + offset as i64,
                    at(50 + offset as i64),
                    serde_json::json!({
                        "task_id": first.task,
                        "agent_id": null,
                        "actor": null,
                        "kind": kind,
                        "reason": "never kept",
                    }),
                ),
                magentos_contracts::Trust::Observed,
            )
            .await
            .unwrap();
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    fs::create_dir_all(&dir).unwrap();
    let catalog = Catalog::built_in();
    magentos_analytics::rollups::refresh(&pool).await.unwrap();
    let engine = PostgresEngine::new(pool);
    let scope = Scope::Project(ProjectId(first.project));

    let mut written = BTreeSet::new();
    for metric in catalog.describe().metrics {
        let query = MetricQuery {
            metrics: vec![metric.name.clone()],
            // By repository, or by agent where facts have no repository.
            group_by: vec![
                AnalyticsName::new(
                    if metric.dimensions.iter().any(|d| d.as_str() == "repository") {
                        "repository"
                    } else {
                        "agent"
                    },
                )
                .unwrap(),
            ],
            filters: Vec::new(),
            time: TimeRange {
                from: at(0),
                to: at(24 * 60),
                grain: Some(TimeGrain::Day),
            },
            limit: None,
        };
        let compiled = compile(&catalog, &query, scope, 1000).unwrap();
        let name = format!("{}.sql", metric.name);
        fs::write(dir.join(&name), format!("{}\n", compiled.sql)).unwrap();
        written.insert(name);

        let result = engine.run(&compiled, scope, 1000).await.unwrap();
        assert!(!result.rows.is_empty(), "{}: no rows", metric.name);
    }
    for entry in fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if !written.contains(&name) {
            fs::remove_file(dir.join(name)).unwrap();
        }
    }
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_service_token_reads_every_project_and_writes_nothing(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let reader = issuer.service_token(&["io.magentos.analytics.read"]);
    let range = json!({"from": at(0), "to": at(60)});
    let (status, answer) = post(
        &app,
        &reader,
        json!({"metrics": ["attempt.ended"], "time": range}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let (status, _) = post(
        &app,
        &issuer.service_token(&[]),
        json!({"metrics": ["attempt.ended"], "time": range}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "no scope, no read");

    let request = Request::post("/analytics/v1/prices")
        .header(header::AUTHORIZATION, format!("Bearer {reader}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN, "it never writes");
}
