//! The API against a real PostgreSQL and a stand-in identity service: who may
//! read, and what a fresh service answers.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use magentos_analytics::{AppState, router};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::ProjectId;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn call(app: &Router, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::get(path);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn administrators_and_agents_read_and_members_do_not(pool: PgPool) {
    let issuer = TestIssuer::new();
    let app = router(AppState {
        pool,
        authenticator: issuer.authenticator(),
    });
    let path = "/analytics/v1/freshness";

    for token in [
        issuer.operator_token(),
        issuer.admin_token(Uuid::new_v4()),
        issuer.agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4())),
    ] {
        let (status, body) = call(&app, path, Some(&token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["as_of"], Value::Null, "nothing applied yet");
    }

    let (status, body) = call(&app, path, Some(&issuer.user_token(Uuid::new_v4()))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(&app, path, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["code"], "UNAUTHENTICATED");
}

#[sqlx::test(migrator = "magentos_analytics::MIGRATOR")]
async fn health_needs_no_token(pool: PgPool) {
    let app = router(AppState {
        pool,
        authenticator: TestIssuer::new().authenticator(),
    });

    assert_eq!(
        call(&app, "/analytics/healthz", None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, "/analytics/readyz", None).await.0,
        StatusCode::NO_CONTENT
    );
}
