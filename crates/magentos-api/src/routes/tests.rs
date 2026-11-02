//! HTTP-level tests for the v1 routes.
//!
//! Requests rejected before touching storage run against a pool that never
//! connects. Tests that persist data use `sqlx::test`, which needs
//! `DATABASE_URL` and migrates a fresh database per test.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use super::router;
use crate::state::AppState;

/// Base64 of 32 zero bytes: a throwaway root key for tests only.
const TEST_ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn app(pool: PgPool) -> Router {
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    router().with_state(AppState::new(pool, cipher))
}

/// Request body for a project owned by the test organization.
fn project_body(name: &str) -> Value {
    json!({
        "name": name,
        "owner": {"owner_type": "organization", "owner_id": Uuid::nil()},
    })
}

/// Inserts the organization that owns the projects created by these tests.
async fn seed_owner(pool: &PgPool) {
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'test-organization')")
        .bind(Uuid::nil())
        .execute(pool)
        .await
        .unwrap();
}

/// App whose database pool never connects, for requests rejected up front.
fn offline_app() -> Router {
    app(PgPool::connect_lazy("postgres://offline.invalid/magentos").unwrap())
}

async fn post(app: &Router, path: &str, key: Option<&str>, body: Value) -> (StatusCode, Value) {
    let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn every_mutation_requires_an_idempotency_key() {
    let app = offline_app();
    let id = Uuid::new_v4();
    let requests = [
        ("/v1/projects".to_owned(), project_body("alpha")),
        (
            "/v1/repositories".to_owned(),
            json!({
                "project_id": id,
                "name": "repo",
                "git_remote_url": "https://example.com/repo.git",
                "default_ref": null,
            }),
        ),
        (
            "/v1/tasks".to_owned(),
            json!({"repository_id": id, "title": "t", "base_sha": "a".repeat(40)}),
        ),
        (
            format!("/v1/tasks/{id}/claim"),
            json!({"agent_id": id, "requested_lease_seconds": 60}),
        ),
    ];

    for (path, body) in requests {
        let (status, error) = post(&app, &path, None, body).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{path}");
    }
}

#[tokio::test]
async fn blank_project_names_are_rejected() {
    let (status, error) = post(
        &offline_app(),
        "/v1/projects",
        Some("key-1"),
        project_body("   "),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn tasks_require_a_full_git_object_id() {
    let (status, error) = post(
        &offline_app(),
        "/v1/tasks",
        Some("key-1"),
        json!({"repository_id": Uuid::new_v4(), "title": "t", "base_sha": "not-a-sha"}),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn zero_second_leases_are_rejected() {
    let (status, error) = post(
        &offline_app(),
        &format!("/v1/tasks/{}/claim", Uuid::new_v4()),
        Some("key-1"),
        json!({"agent_id": Uuid::new_v4(), "requested_lease_seconds": 0}),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
}

#[sqlx::test(migrations = "../../migrations")]
async fn creating_a_project_replays_for_the_same_key(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);

    let (first_status, first) =
        post(&app, "/v1/projects", Some("key-1"), project_body("alpha")).await;
    let (second_status, second) =
        post(&app, "/v1/projects", Some("key-1"), project_body("alpha")).await;

    assert_eq!(first_status, StatusCode::CREATED);
    assert_eq!(second_status, StatusCode::CREATED);
    assert_eq!(first, second);
}

#[sqlx::test(migrations = "../../migrations")]
async fn reusing_a_key_for_different_input_conflicts(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    post(&app, "/v1/projects", Some("key-1"), project_body("alpha")).await;

    let (status, error) = post(&app, "/v1/projects", Some("key-1"), project_body("beta")).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_KEY_REUSED");
}

#[sqlx::test(migrations = "../../migrations")]
async fn claiming_a_missing_task_is_not_found(pool: PgPool) {
    let (status, error) = post(
        &app(pool),
        &format!("/v1/tasks/{}/claim", Uuid::new_v4()),
        Some("key-1"),
        json!({"agent_id": Uuid::new_v4(), "requested_lease_seconds": 60}),
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "NOT_FOUND");
}
