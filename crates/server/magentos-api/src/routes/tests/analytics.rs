//! `/analytics`, forwarded to the analytics service when the deployment runs
//! one, and answered by the API when it does not or the service is away.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};

use super::TEST_ROOT_KEY;
use crate::{routes::router, state::AppState};

fn state(pool: PgPool) -> AppState {
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    AppState::with_policy(
        pool,
        cipher,
        magentos_domain::BaseUrlPolicy::default(),
        crate::routes::test_identity().authenticator(),
        tokio::sync::watch::channel(false).1,
    )
}

async fn query(state: AppState) -> (StatusCode, Value) {
    let response = router(state)
        .oneshot(
            Request::post("/analytics/v1/query")
                .header("authorization", "Bearer some-token")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"metrics": ["attempt.started"]}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn analytics_requests_reach_the_service_unchanged(pool: PgPool) {
    let analytics = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/analytics/v1/query"))
        .and(header("authorization", "Bearer some-token"))
        .and(body_json(json!({"metrics": ["attempt.started"]})))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "VALIDATION_FAILED", "message": "time is required", "retryable": false,
        })))
        .expect(1)
        .mount(&analytics)
        .await;

    let (status, body) =
        query(state(pool).with_analytics_proxy(url::Url::parse(&analytics.uri()).unwrap())).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["message"], "time is required");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_api_says_when_analytics_is_absent_or_away(pool: PgPool) {
    let (status, body) = query(state(pool.clone())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "ANALYTICS_DISABLED");
    assert_eq!(body["retryable"], false);

    // A port bound then released: nothing listens there.
    let away = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        url::Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()
    };
    let (status, body) = query(state(pool).with_analytics_proxy(away)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["code"], "ANALYTICS_UNAVAILABLE");
    assert_eq!(body["retryable"], true);
}
