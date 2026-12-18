//! HTTP-level tests for scoped secrets: management by the operator, values
//! for the lease holder only, and the vault kept in step.

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
    middleware::map_request,
};
use magentos_providers::InMemorySecretStore;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use super::{
    TEST_ROOT_KEY, agent_token, offline_app, operator_by_default, post, post_as, project_body,
    seed_owner, send,
};
use crate::{routes::router, state::AppState};

const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// The app as the operator, with secrets kept in memory.
fn app_with_vault(pool: PgPool) -> (Router, Arc<InMemorySecretStore>) {
    let vault = Arc::new(InMemorySecretStore::default());
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let state = AppState::new(pool, cipher).with_secrets(vault.clone());
    (router(state).layer(map_request(operator_by_default)), vault)
}

async fn put_secret(app: &Router, path: &str, key: &str, body: Value) -> (StatusCode, Value) {
    send(app, Method::PUT, path, None, Some(key), Some(body)).await
}

/// A project of the test organization with a task, claimed by an agent:
/// `(project_id, task_id, agent token, lease epoch)`.
async fn claimed_task(app: &Router) -> (String, String, String, i64) {
    let (_, project) = post(app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, repository) = post(
        app,
        "/v1/repositories",
        Some("repository"),
        json!({
            "project_id": project_id,
            "name": "app",
            "git_remote_url": "https://example.com/app.git",
            "default_ref": null,
            "connection_id": null,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{repository}");
    let (_, task) = post(
        app,
        "/v1/tasks",
        Some("task"),
        json!({"repository_id": repository["id"], "title": "t", "base_sha": BASE_SHA}),
    )
    .await;
    let task_id = task["id"].as_str().unwrap().to_owned();
    let (_, token) = agent_token(app, &project_id, "holder").await;
    let (status, lease) = post_as(
        app,
        &token,
        &format!("/v1/tasks/{task_id}/claim"),
        "claim",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let epoch = lease["lease_epoch"].as_i64().unwrap();
    (project_id, task_id, token, epoch)
}

#[tokio::test]
async fn without_a_vault_secrets_are_not_offered() {
    let app = offline_app();
    let id = Uuid::new_v4();

    let (status, error) = send(
        &app,
        Method::GET,
        &format!("/v1/projects/{id}/secrets"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "SECRETS_DISABLED");

    let (status, error) = put_secret(
        &app,
        &format!("/v1/organizations/{id}/secrets/KEY"),
        "k",
        json!({"value": "v"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "SECRETS_DISABLED");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_operator_sets_lists_and_deletes_without_seeing_values(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, vault) = app_with_vault(pool);
    let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let project_id = project["id"].as_str().unwrap();
    let path = format!("/v1/projects/{project_id}/secrets/TEST_DATABASE_URL");
    let body = json!({"value": "postgres://hidden", "exposure": "harness"});

    let (status, secret) = put_secret(&app, &path, "set-1", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{secret}");
    assert_eq!(secret["name"], "TEST_DATABASE_URL");
    assert_eq!(secret["exposure"], "harness");
    assert_eq!(secret["version"], 1);
    assert_eq!(
        secret["scope"],
        json!({"kind": "project", "id": project_id})
    );
    assert!(!secret.to_string().contains("hidden"));
    let stored = format!("projects/{project_id}/TEST_DATABASE_URL");
    assert_eq!(vault.value(&stored).as_deref(), Some("postgres://hidden"));

    // A retry replays without writing the vault again.
    let (status, replayed) = put_secret(&app, &path, "set-1", body).await;
    assert_eq!((status, &replayed), (StatusCode::OK, &secret));
    let (_, again) = put_secret(&app, &path, "set-2", json!({"value": "next"})).await;
    assert_eq!(again["version"], 2);
    assert_eq!(again["exposure"], "checks");

    let (status, list) = send(
        &app,
        Method::GET,
        &format!("/v1/projects/{project_id}/secrets"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["secrets"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains("next"));

    let (status, deleted) = send(&app, Method::DELETE, &path, None, Some("delete"), None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(vault.value(&stored), None);
    let (status, error) = send(&app, Method::DELETE, &path, None, Some("delete-2"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn bad_names_values_and_scopes_are_refused_before_the_vault(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, vault) = app_with_vault(pool);
    let organization = Uuid::nil();

    for (path, body) in [
        (
            format!("/v1/organizations/{organization}/secrets/lower"),
            json!({"value": "v"}),
        ),
        (
            format!("/v1/organizations/{organization}/secrets/MAGENTOS_TOKEN"),
            json!({"value": "v"}),
        ),
        (
            format!("/v1/organizations/{organization}/secrets/EMPTY"),
            json!({"value": ""}),
        ),
    ] {
        let (status, error) = put_secret(&app, &path, &path, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {error}");
    }
    let missing = Uuid::new_v4();
    let (status, _) = put_secret(
        &app,
        &format!("/v1/users/{missing}/secrets/KEY"),
        "missing",
        json!({"value": "v"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(vault.paths().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_lease_holder_reads_values_that_are_never_cached(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, _vault) = app_with_vault(pool);
    let (project_id, task_id, token, epoch) = claimed_task(&app).await;
    let organization = Uuid::nil();
    for (path, value) in [
        (
            format!("/v1/organizations/{organization}/secrets/SHARED"),
            "org",
        ),
        (
            format!("/v1/organizations/{organization}/secrets/ORG_ONLY"),
            "o",
        ),
        (
            format!("/v1/projects/{project_id}/secrets/SHARED"),
            "project",
        ),
    ] {
        let (status, _) = put_secret(&app, &path, &path, json!({"value": value})).await;
        assert_eq!(status, StatusCode::OK);
    }
    let path = format!("/v1/tasks/{task_id}/secrets?lease_epoch={epoch}");

    let response = app
        .clone()
        .oneshot(
            Request::get(&path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    let values: Vec<(&str, &str)> = body["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|secret| {
            (
                secret["name"].as_str().unwrap(),
                secret["value"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(values, [("ORG_ONLY", "o"), ("SHARED", "project")]);

    // Anyone else, or another lease, is refused.
    let (status, _) = send(&app, Method::GET, &path, None, None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let stale = format!("/v1/tasks/{task_id}/secrets?lease_epoch={}", epoch + 1);
    let (status, error) = send(&app, Method::GET, &stale, Some(&token), None, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "STALE_LEASE");
    let (status, _) = put_secret(
        &app,
        &format!("/v1/projects/{project_id}/secrets/KEY"),
        "agent",
        json!({"value": "v"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the operator may");
    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/v1/projects/{project_id}/secrets/KEY"),
        Some(&token),
        Some("agent-put"),
        Some(json!({"value": "v"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an agent may not");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_forced_delete_purges_the_vault(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, vault) = app_with_vault(pool);
    let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let project_id = project["id"].as_str().unwrap();
    let path = format!("/v1/projects/{project_id}/secrets/KEY");
    put_secret(&app, &path, "set", json!({"value": "v"})).await;

    let (status, error) = send(
        &app,
        Method::DELETE,
        &format!("/v1/projects/{project_id}"),
        None,
        Some("delete"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(vault.paths().len(), 1);

    let (status, deleted) = send(
        &app,
        Method::DELETE,
        &format!("/v1/projects/{project_id}?force=true"),
        None,
        Some("force"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert!(vault.paths().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_environment_reaches_the_lease_holder_once_agents_may_read_it(pool: PgPool) {
    seed_owner(&pool).await;
    let (app, vault) = app_with_vault(pool.clone());
    let (_, task_id, token, epoch) = claimed_task(&app).await;
    let (_, task) = send(
        &app,
        Method::GET,
        &format!("/v1/tasks/{task_id}"),
        None,
        None,
        None,
    )
    .await;
    let repository = task["repository_id"].as_str().unwrap().to_owned();
    let base = format!("/v1/repositories/{repository}/secrets/KEY");
    let in_test = format!("{base}?environment=test");

    let (status, set) = put_secret(&app, &base, "base", json!({"value": "base-value"})).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let (status, set) = put_secret(&app, &in_test, "test", json!({"value": "test-value"})).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["environment"], "test");
    assert_eq!(
        set["scope"],
        json!({"kind": "repository", "id": repository})
    );
    assert_eq!(
        vault
            .value(&format!("repositories/{repository}/env/test/KEY"))
            .as_deref(),
        Some("test-value")
    );
    assert_eq!(
        vault
            .value(&format!("repositories/{repository}/KEY"))
            .as_deref(),
        Some("base-value")
    );

    let (status, error) = put_secret(
        &app,
        &format!("{base}?environment=Not_Valid"),
        "bad",
        json!({"value": "v"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");

    let path = format!("/v1/tasks/{task_id}/secrets?lease_epoch={epoch}");
    let delivered = async || {
        let (status, body) = send(&app, Method::GET, &path, Some(&token), None, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["secrets"][0]["value"].as_str().unwrap().to_owned()
    };
    sqlx::query("UPDATE repositories SET agent_environment = 'test'")
        .execute(&pool)
        .await
        .unwrap();
    // The environment exists, but agents may not read it yet.
    assert_eq!(delivered().await, "base-value");
    sqlx::query("UPDATE environments SET agent_secrets = 'read', require_trusted_host = FALSE")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(delivered().await, "test-value");

    let (status, deleted) = send(
        &app,
        Method::DELETE,
        &format!("/v1/repositories/{repository}?force=true"),
        None,
        Some("force"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert!(vault.paths().is_empty(), "{:?}", vault.paths());
}
