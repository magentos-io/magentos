//! Metrics defined through the API: versioned, scoped to a project or not,
//! checked, and refused when they would cost too much to run.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use common::{at, two_projects};
use magentos_analytics::{AppState, router};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::ProjectId;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn call(
    app: &Router,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn expired(description: &str) -> Value {
    json!({
        "name": "attempt.expired", "description": description, "unit": "count",
        "source": "attempts", "time": "ended_at", "kind": "simple", "aggregate": "count",
        "filters": [{"dimension": "outcome", "op": "eq", "values": ["expired"]}],
    })
}

fn names(body: &Value) -> Vec<&str> {
    body["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|metric| metric["name"].as_str().unwrap())
        .collect()
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_defined_metric_is_versioned_and_queried_like_a_built_in_one(pool: PgPool) {
    two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let admin = issuer.admin_token(Uuid::new_v4());
    let path = "/analytics/v1/metrics";

    let (status, body) = call(
        &app,
        Method::POST,
        path,
        &admin,
        Some(expired("Attempts whose lease lapsed.")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["version"], 1);
    let (status, body) = call(
        &app,
        Method::POST,
        path,
        &admin,
        Some(expired("Attempts whose lease lapsed.")),
    )
    .await;
    assert_eq!(
        (status, body["version"].as_u64()),
        (StatusCode::OK, Some(1)),
        "the same again"
    );
    let (status, body) = call(
        &app,
        Method::POST,
        path,
        &admin,
        Some(expired("Leases that lapsed.")),
    )
    .await;
    assert_eq!(
        (status, body["version"].as_u64()),
        (StatusCode::CREATED, Some(2)),
        "{body}"
    );

    let (_, body) = call(&app, Method::GET, path, &admin, None).await;
    assert!(names(&body).contains(&"attempt.expired"));
    assert!(names(&body).contains(&"attempt.started"));
    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/query",
        &issuer.operator_token(),
        Some(json!({"metrics": ["attempt.expired"], "time": {"from": at(0), "to": at(120)}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["rows"],
        json!([[2.0]]),
        "one lapsed attempt per project"
    );
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_project_metric_is_for_that_project(pool: PgPool) {
    let (first, second) = two_projects(&pool).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let mut metric = expired("Attempts whose lease lapsed.");
    metric["project"] = json!(first.project);
    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/metrics",
        &issuer.operator_token(),
        Some(metric),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let query = json!({"metrics": ["attempt.expired"], "time": {"from": at(0), "to": at(120)}});
    let own = issuer.agent_token(first.agent, ProjectId(first.project));
    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/query",
        &own,
        Some(query.clone()),
    )
    .await;
    assert_eq!(
        (status, &body["rows"]),
        (StatusCode::OK, &json!([[1.0]])),
        "{body}"
    );

    let other = issuer.agent_token(second.agent, ProjectId(second.project));
    let (_, body) = call(&app, Method::GET, "/analytics/v1/metrics", &other, None).await;
    assert!(!names(&body).contains(&"attempt.expired"));
    let (status, _) = call(
        &app,
        Method::POST,
        "/analytics/v1/query",
        &other,
        Some(query),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn a_definition_is_refused_when_unsound_or_too_costly(pool: PgPool) {
    let issuer = TestIssuer::new();
    let operator = issuer.operator_token();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let path = "/analytics/v1/metrics";

    let agent = issuer.agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()));
    let (status, _) = call(&app, Method::POST, path, &agent, Some(expired("x"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let mut built_in = expired("x");
    built_in["name"] = json!("attempt.started");
    let (status, body) = call(&app, Method::POST, path, &operator, Some(built_in)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let mut unsound = expired("x");
    unsound["filters"][0]["dimension"] = json!("mood");
    let (status, body) = call(&app, Method::POST, path, &operator, Some(unsound)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let stingy = router(AppState::new(pool, issuer.authenticator()).with_definition_budget(0.01));
    let (status, body) = call(&stingy, Method::POST, path, &operator, Some(expired("x"))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "QUERY_TOO_EXPENSIVE");
    let (_, body) = call(&stingy, Method::GET, path, &operator, None).await;
    assert!(
        !names(&body).contains(&"attempt.expired"),
        "nothing was recorded"
    );
}
