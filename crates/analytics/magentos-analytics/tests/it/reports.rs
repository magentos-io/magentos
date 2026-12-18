//! What runners report, through `POST /analytics/v1/events`: accepted only
//! from the agent holding the attempt and within its lease, recorded once,
//! queryable, never taken for observed, and erasable.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use common::{Ids, apply, apply_reports, at, lifecycle, reports};
use magentos_analytics::{AppState, Pipeline, ingest, projections, router};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::{EventEnvelope, ProjectId, Trust};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn post(app: &Router, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::post(path)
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

/// A task's life applied, and an app whose clock is past it: the integrated
/// attempt ran from minute 21 to 41.
async fn setup(pool: &PgPool) -> (Ids, std::sync::Arc<TestIssuer>, Router) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    (ids, issuer, app)
}

fn outcomes(body: &Value) -> Vec<&str> {
    body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["outcome"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_agent_reports_its_attempt_once_and_it_can_be_queried(pool: PgPool) {
    let (ids, issuer, app) = setup(&pool).await;
    let agent = issuer.agent_token(ids.agent, ProjectId(ids.project));
    let events = json!({"events": reports(&ids)});

    let (status, body) = post(&app, "/analytics/v1/events", &agent, events.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(outcomes(&body), ["accepted"; 5]);
    let (_, body) = post(&app, "/analytics/v1/events", &agent, events).await;
    assert_eq!(
        outcomes(&body),
        ["duplicate"; 5],
        "sending again is harmless"
    );

    let trusts: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT trust FROM raw_events WHERE event_type LIKE 'io.magentos.attempt.%'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(trusts, ["reported"]);

    let (status, body) = post(
        &app,
        "/analytics/v1/query",
        &issuer.operator_token(),
        json!({
            "metrics": ["usage.tokens", "check.pass_rate", "phase.duration_p50"],
            "time": {"from": at(0), "to": at(120)},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"], json!([[6200.0, 0.5, 210.0]]));

    let (_, body) = post(
        &app,
        "/analytics/v1/query",
        &agent,
        json!({
            "metrics": ["phase.duration_p50"],
            "group_by": ["phase"],
            "time": {"from": at(0), "to": at(120)},
        }),
    )
    .await;
    assert_eq!(body["rows"], json!([["clone", 60.0], ["harness", 360.0]]));
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_report_outside_its_attempt_is_refused_or_put_off(pool: PgPool) {
    let (ids, issuer, app) = setup(&pool).await;
    let agent = issuer.agent_token(ids.agent, ProjectId(ids.project));
    let phase = |task: Uuid, epoch: i64, from: i64, to: i64| {
        json!({"id": Uuid::new_v4(), "type": "phase", "task_id": task, "lease_epoch": epoch,
               "phase": "push", "started_at": at(from), "ended_at": at(to), "succeeded": true})
    };
    let events = json!({"events": [
        phase(ids.task, 2, 30, 40),
        // The first attempt lapsed at minute 18.
        phase(ids.task, 1, 25, 30),
        // Before the claim, beyond the clock's leeway.
        phase(ids.task, 2, 10, 22),
        // A task analytics has not heard of yet.
        phase(Uuid::new_v4(), 1, 30, 31),
    ]});

    let (status, body) = post(&app, "/analytics/v1/events", &agent, events.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(outcomes(&body), ["accepted", "refused", "refused", "retry"]);
    assert!(
        body["results"][1]["reason"]
            .as_str()
            .unwrap()
            .contains("lease")
    );

    let other = issuer.agent_token(Uuid::new_v4(), ProjectId(ids.project));
    let (_, body) = post(
        &app,
        "/analytics/v1/events",
        &other,
        json!({"events": [phase(ids.task, 2, 30, 40)]}),
    )
    .await;
    assert_eq!(outcomes(&body), ["refused"], "only the holder reports");

    for token in [issuer.operator_token(), issuer.admin_token(Uuid::new_v4())] {
        let (status, body) = post(&app, "/analytics/v1/events", &token, events.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, body) = post(&app, "/analytics/v1/events", &agent, json!({"events": []})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let facts: i64 = sqlx::query_scalar("SELECT count(*) FROM fact_phase")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(facts, 1);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_report_on_the_bus_is_not_taken_for_observed(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;
    let report = serde_json::from_value(reports(&ids)[0].clone()).unwrap();
    let event: EventEnvelope = ingest::envelope(ids.agent, report);

    pipeline.apply(event, Trust::Observed).await.unwrap();

    let facts: i64 = sqlx::query_scalar("SELECT count(*) FROM fact_phase")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(facts, 0);
    let dead: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM dead_events WHERE reason LIKE '%POST /analytics/v1/events%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(dead, 1);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_deleted_agent_is_named_in_no_report(pool: PgPool) {
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;
    apply_reports(&pipeline, &ids, &reports(&ids)).await;
    apply(
        &pipeline,
        &[EventEnvelope::new(
            100,
            "io.magentos.resource.deleted.v1",
            "agent",
            ids.agent,
            2,
            at(50),
            json!({"resource": "agent", "id": ids.agent, "forced": false}),
        )],
    )
    .await;

    let needle = ids.agent.to_string();
    for table in ["raw_events", "fact_phase", "fact_check_run", "fact_usage"] {
        let found: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM {table} row WHERE to_jsonb(row)::text LIKE '%' || $1 || '%'"
        ))
        .bind(&needle)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(found, 0, "the agent is still named in {table}");
    }
    let usage: i64 = sqlx::query_scalar("SELECT count(*) FROM fact_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(usage, 1, "the facts stay, under a pseudonym");
}
