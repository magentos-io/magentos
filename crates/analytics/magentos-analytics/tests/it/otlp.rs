//! The OTLP/HTTP receiver: what an agent's exporter sends is kept as
//! reported points, once, within its project; what cannot be kept is
//! counted back to the sender.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use chrono::{Duration, Utc};
use common::two_projects;
use magentos_analytics::{AppState, Pipeline, otlp, projections, router};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::{ProjectId, Trust};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PATH: &str = "/analytics/v1/otlp/v1/metrics";

async fn send(app: &Router, token: &str, content_type: &str, body: String) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(PATH)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn nanos(minutes_ago: i64) -> String {
    (Utc::now() - Duration::minutes(minutes_ago))
        .timestamp_nanos_opt()
        .unwrap()
        .to_string()
}

/// What Claude Code's exporter sends, give or take: a delta counter of
/// tokens, a gauge, a delta histogram, and what is not kept.
fn export() -> Value {
    let attributes = json!([
        {"key": "type", "value": {"stringValue": "input"}},
        {"key": "model", "value": {"stringValue": "claude-opus-5-5"}},
    ]);
    json!({"resourceMetrics": [{
        "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "claude-code"}}]},
        "scopeMetrics": [{"metrics": [
            {"name": "claude_code.token.usage", "unit": "tokens",
             "sum": {"aggregationTemporality": 1, "isMonotonic": true, "dataPoints": [
                 {"attributes": attributes, "timeUnixNano": nanos(2), "asInt": "1200"},
                 {"attributes": attributes, "timeUnixNano": nanos(1), "asDouble": 800.0},
             ]}},
            {"name": "claude_code.session.active", "gauge": {"dataPoints": [
                {"timeUnixNano": nanos(1), "asInt": 1},
            ]}},
            {"name": "claude_code.tool.duration", "unit": "ms",
             "histogram": {"aggregationTemporality": "AGGREGATION_TEMPORALITY_DELTA", "dataPoints": [
                 {"timeUnixNano": nanos(1), "count": "4", "sum": 1000.0},
             ]}},
            {"name": "claude_code.cost.usage",
             "sum": {"aggregationTemporality": 2, "dataPoints": [
                 {"timeUnixNano": nanos(1), "asDouble": 0.3},
             ]}},
            {"name": "latency", "summary": {"dataPoints": [{"timeUnixNano": nanos(1)}]}},
            {"name": "stale", "gauge": {"dataPoints": [
                {"timeUnixNano": nanos(3 * 24 * 60), "asInt": 1},
            ]}},
        ]}],
    }]})
}

async fn points(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM fact_point")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn an_export_is_kept_once_and_queried_within_its_project(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let agent = issuer.agent_token(first.agent, ProjectId(first.project));

    let sent = export().to_string();
    let (status, body) = send(&app, &agent, "application/json", sent.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["partialSuccess"]["rejectedDataPoints"], "3", "{body}");
    assert_eq!(
        body["partialSuccess"]["errorMessage"],
        "sums are kept with delta temporality only"
    );
    assert_eq!(points(&pool).await, 4);
    let (status, _) = send(&app, &agent, "application/json", sent).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        points(&pool).await,
        4,
        "the exporter retried the same export"
    );
    let trust: Vec<String> = sqlx::query_scalar("SELECT DISTINCT trust FROM fact_point")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(trust, ["reported"]);

    let query = json!({
        "metrics": ["point.sum"], "group_by": ["name"],
        "filters": [{"dimension": "name", "op": "eq", "values": ["claude_code.token.usage"]}],
        "time": {"from": Utc::now() - Duration::hours(1), "to": Utc::now() + Duration::minutes(5)},
    });
    let request = |token: &str| {
        Request::builder()
            .method(Method::POST)
            .uri("/analytics/v1/query")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(query.to_string()))
            .unwrap()
    };
    let response = app.clone().oneshot(request(&agent)).await.unwrap();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(
        body["rows"],
        json!([["claude_code.token.usage", 2000.0]]),
        "a retried export counts once: {body}"
    );

    let other = issuer.agent_token(second.agent, ProjectId(second.project));
    let response = app.clone().oneshot(request(&other)).await.unwrap();
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["rows"], json!([]), "another project sees none of it");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn what_cannot_be_kept_is_refused(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let agent = issuer.agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()));

    let (status, _) = send(
        &app,
        &issuer.operator_token(),
        "application/json",
        export().to_string(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "points come from agents");
    let (status, body) = send(&app, &agent, "application/x-protobuf", String::new()).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{body}");
    let (status, _) = send(&app, &agent, "application/json", "{".to_owned()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let many: Vec<Value> = (0..1001)
        .map(|_| json!({"timeUnixNano": nanos(1), "asInt": 1}))
        .collect();
    let export = json!({"resourceMetrics": [{"scopeMetrics": [{"metrics": [
        {"name": "many", "gauge": {"dataPoints": many}},
    ]}]}]});
    let (status, _) = send(&app, &agent, "application/json", export.to_string()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(points(&pool).await, 0);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn points_on_the_bus_are_set_aside_and_old_ones_pruned(pool: PgPool) {
    let pipeline = Pipeline::new(pool.clone(), projections());
    let agent = Uuid::new_v4();
    let request: otlp::ExportRequest = serde_json::from_value(export()).unwrap();
    let sorted = otlp::sort(&request, Utc::now()).unwrap();
    assert_eq!((sorted.points.len(), sorted.rejected), (4, 3));
    let event = otlp::envelope(agent, ProjectId(Uuid::new_v4()), sorted.points, Utc::now());

    pipeline
        .apply(event.clone(), Trust::Observed)
        .await
        .unwrap();
    assert_eq!(
        points(&pool).await,
        0,
        "the bus carries what services witnessed"
    );

    pipeline.apply(event, Trust::Reported).await.unwrap();
    assert_eq!(points(&pool).await, 4);
    let retention = std::time::Duration::from_secs(24 * 60 * 60);
    assert_eq!(otlp::prune(&pool, retention, Utc::now()).await.unwrap(), 0);
    let later = Utc::now() + Duration::days(2);
    assert_eq!(otlp::prune(&pool, retention, later).await.unwrap(), 4);
    let raw: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM raw_events WHERE event_type = 'io.magentos.telemetry.points_reported.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(raw, 0);
}
