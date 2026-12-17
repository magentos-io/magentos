//! What model tokens cost: built-in prices, prices administrators define,
//! and usage costed at the price in force when it happened.
//!
//! Requires `DATABASE_URL`; each test runs in its own migrated database.

use crate::common;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use common::{Ids, apply, apply_reports, at, lifecycle};
use magentos_analytics::{AppState, Pipeline, pricing, projections, router};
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

fn usage(ids: &Ids, minute: i64) -> Value {
    json!({"id": Uuid::new_v4(), "type": "usage", "task_id": ids.task, "lease_epoch": 2,
           "model": "claude-opus-5-5", "input_tokens": 1_000_000, "output_tokens": 100_000,
           "cache_read_tokens": 2_000_000, "cache_write_tokens": 0, "at": at(minute)})
}

fn price(valid_from: Value, input: f64) -> Value {
    json!({"model": "claude-opus-5-5", "valid_from": valid_from, "input_per_mtok": input,
           "output_per_mtok": 20.0, "cache_read_per_mtok": 0.2, "cache_write_per_mtok": 5.0})
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn usage_is_costed_at_the_price_in_force_when_it_happened(pool: PgPool) {
    pricing::install(&pool).await.unwrap();
    pricing::install(&pool).await.unwrap();
    let ids = Ids::new();
    let pipeline = Pipeline::new(pool.clone(), projections());
    apply(&pipeline, &lifecycle(&ids)).await;
    apply_reports(&pipeline, &ids, &[usage(&ids, 25), usage(&ids, 35)]).await;
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool.clone(), issuer.authenticator()));
    let admin = issuer.admin_token(Uuid::new_v4());

    // A negotiated rate from minute 30 on.
    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/prices",
        &admin,
        Some(price(json!(at(30)), 2.0)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["origin"], "defined");
    let (status, again) = call(
        &app,
        Method::POST,
        "/analytics/v1/prices",
        &admin,
        Some(price(json!(at(30)), 2.0)),
    )
    .await;
    assert_eq!(
        (status, &again["id"]),
        (StatusCode::CREATED, &body["id"]),
        "defining it again is harmless"
    );
    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/prices",
        &admin,
        Some(price(json!(at(30)), 3.0)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/query",
        &issuer.operator_token(),
        Some(json!({"metrics": ["usage.cost"], "time": {"from": at(0), "to": at(120)}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // List price at minute 25: 4 + 2 + 0.4; the rate at minute 35: 2 + 2 + 0.4.
    let cost = body["rows"][0][0].as_f64().unwrap();
    assert!((cost - (6.4 + 4.4)).abs() < 1e-9, "{cost}");

    let (status, body) = call(&app, Method::GET, "/analytics/v1/prices", &admin, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let opus: Vec<&Value> = body["prices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|price| price["model"] == "claude-opus-5-5")
        .collect();
    assert_eq!(
        opus.len(),
        2,
        "installing twice keeps one built-in price: {opus:?}"
    );
    assert_eq!(opus[0]["origin"], "built_in");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn only_administrators_define_sane_prices(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState::new(pool, issuer.authenticator()));
    let agent = issuer.agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()));

    let (status, _) = call(
        &app,
        Method::POST,
        "/analytics/v1/prices",
        &agent,
        Some(price(json!(at(0)), 1.0)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&app, Method::GET, "/analytics/v1/prices", &agent, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "everyone who reads analytics reads prices"
    );
    let (status, body) = call(
        &app,
        Method::POST,
        "/analytics/v1/prices",
        &issuer.operator_token(),
        Some(price(json!(at(0)), -1.0)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn installing_the_same_prices_again_logs_nothing(pool: PgPool) {
    magentos_analytics::pricing::install(&pool).await.unwrap();
    let logged = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM change_log WHERE table_name = 'prices'")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let first = logged().await;
    assert!(first > 0, "the first installation is logged");
    magentos_analytics::pricing::install(&pool).await.unwrap();
    assert_eq!(logged().await, first);
}
