//! HTTP-level tests for the v1 routes.
//!
//! Requests rejected before touching storage run against a pool that never
//! connects. Tests that persist data use `sqlx::test`, which needs
//! `DATABASE_URL` and migrates a fresh database per test.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderValue, Method, Request, StatusCode, header},
    middleware::map_request,
};
use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

use super::{TEST_OPERATOR_TOKEN, router, test_identity};
use crate::state::AppState;

mod access;
mod agents;
mod analytics;
mod attempts;
mod browser;
mod catalog;
mod changes;
mod environments;
mod oauth;
mod roles;
mod scoped_roles;
mod secrets;

/// Base64 of 32 zero bytes: a throwaway root key for tests only.
const TEST_ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// The app as the operator: requests without an Authorization header get the
/// operator token. Pass a token explicitly to act as an agent.
fn app(pool: PgPool) -> Router {
    bare_app(pool).layer(map_request(operator_by_default))
}

/// The app without a default token, for authentication tests.
fn bare_app(pool: PgPool) -> Router {
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    router(AppState::new(pool, cipher))
}

async fn operator_by_default(mut request: Request<Body>) -> Request<Body> {
    request
        .headers_mut()
        .entry(header::AUTHORIZATION)
        .or_insert_with(|| {
            HeaderValue::from_str(&format!("Bearer {TEST_OPERATOR_TOKEN}")).unwrap()
        });
    request
}

/// Sends a request with an explicit bearer token, or none, and decodes the
/// JSON answer (`null` when the body is not JSON).
async fn send(
    app: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    key: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key);
    }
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

/// Posts as the agent holding `token`.
async fn post_as(
    app: &Router,
    token: &str,
    path: &str,
    key: &str,
    body: Value,
) -> (StatusCode, Value) {
    send(app, Method::POST, path, Some(token), Some(key), Some(body)).await
}

/// Reads as the agent holding `token`.
async fn get_as(app: &Router, token: &str, path: &str) -> (StatusCode, Value) {
    send(app, Method::GET, path, Some(token), None, None).await
}

/// Registers an agent in `project_id` and returns `(agent_id, key)`: a key
/// the test identity service exchanges for the agent's access tokens, as the
/// identity service would one it issued.
async fn agent_token(app: &Router, project_id: &str, name: &str) -> (String, String) {
    let (status, agent) = post(
        app,
        &format!("/v1/projects/{project_id}/agents"),
        Some(&format!("agent-{name}")),
        json!({"name": name}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{agent}");
    let agent_id = agent["id"].as_str().unwrap().to_owned();
    let key = format!("mag_{}", Uuid::new_v4().simple());
    test_identity().accept_agent_credential(
        &key,
        Uuid::parse_str(&agent_id).unwrap(),
        magentos_contracts::ProjectId(Uuid::parse_str(project_id).unwrap()),
    );
    (agent_id, key)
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

/// A user, as the identity service's account events create one; returns its id.
async fn provision_user(pool: &PgPool, name: &str) -> String {
    let id = Uuid::new_v4();
    let account = magentos_contracts::AccountResponse {
        id: magentos_contracts::UserId(id),
        mrn: magentos_contracts::Mrn::new("user", id),
        email: Some(format!("{id}@example.com")),
        display_name: name.to_owned(),
        status: magentos_contracts::AccountStatus::Invited,
        instance_role: magentos_contracts::InstanceRole::Member,
        created_at: chrono::Utc::now(),
        activated_at: None,
        disabled_at: None,
    };
    magentos_storage::Store::new(pool.clone())
        .provision_user(&account)
        .await
        .unwrap();
    id.to_string()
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
    // A route that is gone answers with no body.
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn every_mutation_requires_an_idempotency_key() {
    let app = offline_app();
    let id = Uuid::new_v4();
    let requests = [
        ("/v1/projects".to_owned(), project_body("alpha")),
        (
            "/v1/groups".to_owned(),
            json!({"organization_id": id, "name": "team"}),
        ),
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
        ("/v1/organizations".to_owned(), json!({"name": "org"})),
        (
            "/v1/connections".to_owned(),
            json!({
                "name": "git",
                "owner": {"owner_type": "organization", "owner_id": id},
                "provider": "generic_git",
                "auth_method": "public",
                "provider_config": {},
            }),
        ),
        (
            format!("/v1/projects/{id}/agents"),
            json!({"name": "agent"}),
        ),
        (
            "/v1/roles".to_owned(),
            json!({"name": "reviewer", "permissions": ["io.magentos.change.review"]}),
        ),
        (
            "/v1/role-bindings".to_owned(),
            json!({"role": "viewer", "user_id": id, "project_id": id}),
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
async fn a_token_with_a_line_break_is_refused_when_the_connection_is_created() {
    let body = |credential: &str| {
        json!({
            "name": "gh",
            "owner": {"owner_type": "organization", "owner_id": Uuid::nil()},
            "provider": "github",
            "auth_method": "personal_access_token",
            "provider_config": {},
            "credential": credential,
        })
    };

    for credential in ["ghp_abc\r\n", "ghp_abc\n", " ghp_abc"] {
        let (status, error) = post(
            &offline_app(),
            "/v1/connections",
            Some("key"),
            body(credential),
        )
        .await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{credential:?}");
        assert_eq!(error["code"], "VALIDATION_FAILED");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("trailing newline"),
            "the answer says what to fix: {error}"
        );
        assert!(
            !error.to_string().contains("ghp_abc"),
            "the secret is not echoed"
        );
    }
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn reusing_a_key_for_different_input_conflicts(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    post(&app, "/v1/projects", Some("key-1"), project_body("alpha")).await;

    let (status, error) = post(&app, "/v1/projects", Some("key-1"), project_body("beta")).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_KEY_REUSED");
}

async fn get(app: &Router, path: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn resources_can_be_fetched_and_filtered(pool: PgPool) {
    let user_id = &provision_user(&pool, "read-user").await;
    let app = app(pool);
    let (status, organization) = post(
        &app,
        "/v1/organizations",
        Some(&Uuid::new_v4().to_string()),
        json!({"name": "read-organization"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let organization_id = organization["id"].as_str().unwrap();

    // Users are the identity service's: the control plane no longer creates them.
    let (status, _) = post(&app, "/v1/users", Some("u"), json!({"name": "ada"})).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    let (status, project) = post(
        &app,
        "/v1/projects",
        Some("read-project"),
        json!({
            "name": "read-project",
            "owner": {"owner_type": "user", "owner_id": user_id},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let project_id = project["id"].as_str().unwrap();

    let (status, repository) = post(
        &app,
        "/v1/repositories",
        Some("read-repository"),
        json!({
            "project_id": project_id,
            "name": "read-repository",
            "git_remote_url": "https://example.com/read-repository.git",
            "default_ref": null,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let repository_id = repository["id"].as_str().unwrap();

    let (status, connection) = post(
        &app,
        "/v1/connections",
        Some(&Uuid::new_v4().to_string()),
        json!({
            "name": "read-connection",
            "owner": {"owner_type": "user", "owner_id": user_id},
            "provider": "generic_git",
            "auth_method": "public",
            "provider_config": {},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let connection_id = connection["id"].as_str().unwrap();

    for (path, id) in [
        ("/v1/organizations", organization_id),
        ("/v1/users", user_id),
        ("/v1/projects", project_id),
        ("/v1/repositories", repository_id),
        ("/v1/connections", connection_id),
    ] {
        let (status, resource) = get(&app, &format!("{path}/{id}")).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(resource["id"], id, "{path}");
    }

    for (path, collection) in [
        ("/v1/organizations?limit=1", "organizations"),
        ("/v1/users?limit=1", "users"),
        (&format!("/v1/projects?user_id={user_id}"), "projects"),
        (
            &format!("/v1/repositories?project_id={project_id}"),
            "repositories",
        ),
        (
            &format!("/v1/connections?user_id={user_id}&provider=generic_git&status=active"),
            "connections",
        ),
    ] {
        let (status, result) = get(&app, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(result[collection].as_array().unwrap().len(), 1, "{path}");
    }
}

/// Creates a project, a project-owned public connection, and a repository
/// that uses it. Returns `(project_id, connection_id, repository_id)`.
async fn seed_repository(app: &Router) -> (String, String, String) {
    let (_, project) = post(app, "/v1/projects", Some("project"), project_body("alpha")).await;
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, connection) = post(
        app,
        "/v1/connections",
        Some(&Uuid::new_v4().to_string()),
        json!({
            "name": "public-git",
            "owner": {"owner_type": "project", "owner_id": project_id},
            "provider": "generic_git",
            "auth_method": "public",
            "provider_config": {},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let connection_id = connection["id"].as_str().unwrap().to_owned();
    let (status, repository) = post(
        app,
        "/v1/repositories",
        Some("repository"),
        json!({
            "project_id": project_id,
            "name": "repo",
            "git_remote_url": "https://example.com/repo.git",
            "default_ref": null,
            "connection_id": connection_id,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let repository_id = repository["id"].as_str().unwrap().to_owned();
    (project_id, connection_id, repository_id)
}

#[tokio::test]
async fn listing_rejects_unknown_statuses_and_zero_limits() {
    let app = offline_app();

    for query in ["status=unknown", "limit=0", "limit=many", "after=page-2"] {
        let (status, error) = get(&app, &format!("/v1/tasks?{query}")).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{query}");
    }
}

#[tokio::test]
async fn blank_tracker_ticket_ids_are_rejected() {
    let (status, error) = post(
        &offline_app(),
        "/v1/tasks",
        Some("key-1"),
        json!({
            "repository_id": Uuid::new_v4(),
            "title": "t",
            "base_sha": "a".repeat(40),
            "external_link": {"connection_id": Uuid::new_v4(), "external_id": "  "},
        }),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn creating_a_task_for_a_missing_repository_is_not_found(pool: PgPool) {
    let (status, error) = post(
        &app(pool),
        "/v1/tasks",
        Some("key-1"),
        json!({"repository_id": Uuid::new_v4(), "title": "t", "base_sha": "a".repeat(40)}),
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "NOT_FOUND");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_exposes_the_chain_from_owner_to_git_connection(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, connection_id, repository_id) = seed_repository(&app).await;
    let (status, task) = post(
        &app,
        "/v1/tasks",
        Some("task"),
        json!({
            "repository_id": repository_id,
            "title": "t",
            "base_sha": "a".repeat(40),
            "external_link": {
                "connection_id": connection_id,
                "external_id": "PROJ-1",
                "url": "https://tracker.example.com/PROJ-1",
            },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, detail) = get(&app, &format!("/v1/tasks/{}", task["id"].as_str().unwrap())).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["status"], "ready");
    assert_eq!(detail["project_id"], project_id);
    assert_eq!(detail["owner"]["owner_type"], "organization");
    assert_eq!(detail["repository"]["id"], repository_id);
    assert_eq!(detail["repository"]["connection_id"], connection_id);
    assert_eq!(detail["lease"], Value::Null);
    assert_eq!(detail["external_link"]["provider"], "generic_git");
    assert_eq!(detail["external_link"]["connection_id"], connection_id);
    assert_eq!(detail["external_link"]["external_id"], "PROJ-1");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn tracker_links_reject_connections_the_project_cannot_use(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, _, repository_id) = seed_repository(&app).await;
    let (_, other_project) = post(&app, "/v1/projects", Some("other"), project_body("beta")).await;
    let (_, foreign) = post(
        &app,
        "/v1/connections",
        Some(&Uuid::new_v4().to_string()),
        json!({
            "name": "foreign",
            "owner": {"owner_type": "project", "owner_id": other_project["id"]},
            "provider": "generic_git",
            "auth_method": "public",
            "provider_config": {},
        }),
    )
    .await;

    let (status, error) = post(
        &app,
        "/v1/tasks",
        Some("task"),
        json!({
            "repository_id": repository_id,
            "title": "t",
            "base_sha": "a".repeat(40),
            "external_link": {"connection_id": foreign["id"], "external_id": "PROJ-1"},
        }),
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "CONFLICT");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_lease_lifecycle_is_fenced_by_epoch(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, _, repository_id) = seed_repository(&app).await;
    let (_, task) = post(
        &app,
        "/v1/tasks",
        Some("task"),
        json!({"repository_id": repository_id, "title": "t", "base_sha": "a".repeat(40)}),
    )
    .await;
    let path = format!("/v1/tasks/{}", task["id"].as_str().unwrap());
    let (agent, token) = agent_token(&app, &project_id, "first").await;
    let (_, other) = agent_token(&app, &project_id, "second").await;

    let (status, lease) = post_as(
        &app,
        &token,
        &format!("{path}/claim"),
        "claim-1",
        json!({"requested_lease_seconds": 60}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lease["lease_epoch"], 1);
    let (_, detail) = get(&app, &path).await;
    assert_eq!(
        detail["lease"]["holder_id"],
        agent.as_str(),
        "the token names the holder"
    );

    let (status, error) = post_as(
        &app,
        &token,
        &format!("{path}/renew"),
        "renew-stale",
        json!({"lease_epoch": 7, "requested_lease_seconds": 60}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "STALE_LEASE");

    let (status, renewed) = post_as(
        &app,
        &token,
        &format!("{path}/renew"),
        "renew-1",
        json!({"lease_epoch": 1, "requested_lease_seconds": 120}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renewed["lease_epoch"], 1);

    let (status, released) = post_as(
        &app,
        &token,
        &format!("{path}/release"),
        "release-1",
        json!({"lease_epoch": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(released["status"], "ready");

    let (status, lease) = post_as(
        &app,
        &other,
        &format!("{path}/claim"),
        "claim-2",
        json!({"requested_lease_seconds": 60}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lease["lease_epoch"], 2);

    let (_, log) = get(&app, "/v1/logs?operation=tasks.claim&table=leases").await;
    let entry = &log["entries"][0];
    assert_eq!(entry["actor_kind"], "agent");
    assert_ne!(
        entry["actor"],
        agent.as_str(),
        "the latest claim is the second agent's"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn listing_filters_by_repository_and_status(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, _, repository_id) = seed_repository(&app).await;
    for key in ["a", "b"] {
        post(
            &app,
            "/v1/tasks",
            Some(key),
            json!({"repository_id": repository_id, "title": key, "base_sha": "a".repeat(40)}),
        )
        .await;
    }

    let (status, listed) = get(
        &app,
        &format!("/v1/tasks?repository_id={repository_id}&status=ready&limit=1"),
    )
    .await;
    let (_, claimed) = get(&app, "/v1/tasks?status=claimed").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(listed["tasks"][0]["title"], "a");
    assert!(claimed["tasks"].as_array().unwrap().is_empty());
    assert!(claimed.get("next_after").is_none(), "{claimed}");

    // The next page continues after the first.
    let after = listed["next_after"].as_str().expect("a page follows");
    let (status, next) = get(
        &app,
        &format!("/v1/tasks?repository_id={repository_id}&limit=1&after={after}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["tasks"][0]["title"], "b");
    assert!(next.get("next_after").is_none(), "{next}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn listing_filters_by_project(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, _, repository_id) = seed_repository(&app).await;
    post(
        &app,
        "/v1/tasks",
        Some("a"),
        json!({"repository_id": repository_id, "title": "a", "base_sha": "a".repeat(40)}),
    )
    .await;

    let (_, mine) = get(&app, &format!("/v1/tasks?project_id={project_id}")).await;
    let (_, other) = get(&app, &format!("/v1/tasks?project_id={}", Uuid::new_v4())).await;

    assert_eq!(mine["tasks"].as_array().unwrap().len(), 1, "{mine}");
    assert!(other["tasks"].as_array().unwrap().is_empty(), "{other}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn groups_nest_and_report_conflicts_over_http(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let org = Uuid::nil();

    let (status, root) = post(
        &app,
        "/v1/groups",
        Some("root"),
        json!({"organization_id": org, "name": "root"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        root["mrn"],
        format!("mrn:io.magentos:group:{}", root["id"].as_str().unwrap())
    );

    let (status, child) = post(
        &app,
        "/v1/groups",
        Some("child"),
        json!({"organization_id": org, "parent_group_id": root["id"], "name": "child"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(child["parent_group_id"], root["id"]);

    let (status, body) = post(
        &app,
        "/v1/groups",
        Some("duplicate"),
        json!({"organization_id": org, "name": "root"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "CONFLICT");
}

#[tokio::test]
async fn group_requests_are_validated_before_storage() {
    let app = offline_app();

    let (status, body) = post(
        &app,
        "/v1/groups",
        Some("blank"),
        json!({"organization_id": Uuid::nil(), "name": "  "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "VALIDATION_FAILED");
}

#[tokio::test]
async fn tag_requests_are_validated_before_storage() {
    let app = offline_app();
    let id = Uuid::new_v4();

    for (path, body) in [
        (format!("/v1/tags/task/{id}/Bad.Key"), json!({"value": "a"})),
        (format!("/v1/tags/task/{id}/team"), json!({"value": "a\nb"})),
        (format!("/v1/tags/group/{id}/team"), json!({"value": "a"})),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::put(path.as_str())
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("Idempotency-Key", "key")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }

    for path in [
        "/v1/tasks?tag=Bad",
        "/v1/projects?tag=Bad",
        "/v1/repositories?tag=Bad",
    ] {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }
}

/// App whose tracker transport may reach the loopback mock servers of these tests.
fn tracker_app(pool: PgPool) -> Router {
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let policy = BaseUrlPolicy {
        allow_private_hosts: true,
    };
    router(
        AppState::with_policy(
            pool,
            cipher,
            policy,
            test_identity().authenticator(),
            tokio::sync::watch::channel(false).1,
        )
        .without_oauth_environment(),
    )
    .layer(map_request(operator_by_default))
}

async fn get_response(app: &Router, path: &str) -> (StatusCode, axum::http::HeaderMap, Value) {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, headers, serde_json::from_slice(&bytes).unwrap())
}

/// Registers a token connection owned by the test organization and returns its id.
async fn seed_tracker_connection(app: &Router, provider: &str, provider_config: Value) -> String {
    let (status, connection) = post(
        app,
        "/v1/connections",
        Some(&Uuid::new_v4().to_string()),
        json!({
            "name": format!("{provider}-connection"),
            "owner": {"owner_type": "organization", "owner_id": Uuid::nil()},
            "provider": provider,
            "auth_method": "personal_access_token",
            "provider_config": provider_config,
            "credential": "ghp_test_token",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    connection["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn tracker_reads_use_the_connection_and_never_expose_its_credential(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user/repos"))
        .and(header("authorization", "Bearer ghp_test_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "full_name": "acme/app",
            "name": "app",
            "html_url": "https://github.com/acme/app",
            "default_branch": "main",
        }])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/issues"))
        .and(query_param("state", "closed"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "number": 3,
            "title": "Fix login",
            "body": "It fails",
            "state": "closed",
            "html_url": "https://github.com/acme/app/issues/3",
            "labels": [],
            "assignees": [],
            "updated_at": "2026-11-01T10:00:00Z",
        }])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/issues/3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "number": 3,
            "title": "Fix login",
            "body": "It fails",
            "state": "open",
            "labels": [],
            "assignees": [],
        })))
        .mount(&server)
        .await;
    let connection_id =
        seed_tracker_connection(&app, "github", json!({"base_url": server.uri()})).await;

    let (status, _, discovered) =
        get_response(&app, &format!("/v1/connections/{connection_id}/discover")).await;
    let (list_status, _, issues) = get_response(
        &app,
        &format!("/v1/connections/{connection_id}/issues?target=acme/app&state=done&limit=10"),
    )
    .await;
    let (issue_status, _, issue) = get_response(
        &app,
        &format!("/v1/connections/{connection_id}/issue?external_id=acme/app%233"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{discovered}");
    assert_eq!(discovered["items"][0]["target"], "acme/app");
    assert_eq!(discovered["items"][0]["kind"], "repository");
    assert_eq!(discovered["next_cursor"], Value::Null);
    assert_eq!(list_status, StatusCode::OK, "{issues}");
    assert_eq!(issues["items"][0]["external_id"], "acme/app#3");
    assert_eq!(issues["items"][0]["state"], "done");
    assert_eq!(issue_status, StatusCode::OK, "{issue}");
    assert_eq!(issue["state"], "open");
    for body in [&discovered, &issues, &issue] {
        assert!(!body.to_string().contains("ghp_test_token"));
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_issue_is_opened_once_per_key_through_the_connection(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool.clone());
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/acme/app/issues"))
        .and(header("authorization", "Bearer ghp_test_token"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "number": 12,
            "title": "Speed up the login",
            "body": "It takes 4 seconds",
            "state": "open",
            "html_url": "https://github.com/acme/app/issues/12",
            "labels": [],
            "assignees": [],
        })))
        .expect(1)
        .mount(&server)
        .await;
    let connection_id =
        seed_tracker_connection(&app, "github", json!({"base_url": server.uri()})).await;
    let route = format!("/v1/connections/{connection_id}/issues");
    let body = json!({
        "target": "acme/app",
        "title": "Speed up the login",
        "description": "It takes 4 seconds",
    });

    let (status, issue) = post(&app, &route, Some("issue-1"), body.clone()).await;
    let (replayed, again) = post(&app, &route, Some("issue-1"), body.clone()).await;
    let (reused, reuse_error) = post(
        &app,
        &route,
        Some("issue-1"),
        json!({"target": "acme/app", "title": "Something else"}),
    )
    .await;
    let (missing_key, _) = post(&app, &route, None, body).await;
    let (invalid, _) = post(
        &app,
        &route,
        Some("issue-2"),
        json!({"target": "acme/app", "title": " "}),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED, "{issue}");
    assert_eq!(issue["external_id"], "acme/app#12");
    assert_eq!(issue["url"], "https://github.com/acme/app/issues/12");
    assert_eq!(replayed, StatusCode::CREATED);
    assert_eq!(again, issue);
    assert_eq!(reused, StatusCode::CONFLICT);
    assert_eq!(reuse_error["code"], "IDEMPOTENCY_KEY_REUSED");
    assert_eq!(missing_key, StatusCode::BAD_REQUEST);
    assert_eq!(invalid, StatusCode::BAD_REQUEST);
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE event_type = 'io.magentos.connection.issue_created.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn provider_rate_limits_surface_as_retryable_service_errors(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "12"))
        .mount(&server)
        .await;
    let connection_id =
        seed_tracker_connection(&app, "github", json!({"base_url": server.uri()})).await;

    let (status, headers, error) =
        get_response(&app, &format!("/v1/connections/{connection_id}/discover")).await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["code"], "PROVIDER_RATE_LIMITED");
    assert_eq!(error["retryable"], true);
    assert_eq!(headers["retry-after"], "12");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn rejected_provider_credentials_are_a_bad_gateway_that_retrying_cannot_fix(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let connection_id =
        seed_tracker_connection(&app, "github", json!({"base_url": server.uri()})).await;

    let (status, _, error) =
        get_response(&app, &format!("/v1/connections/{connection_id}/discover")).await;

    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(error["code"], "PROVIDER_ERROR");
    assert_eq!(error["retryable"], false);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_missing_provider_issue_is_not_found(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let connection_id =
        seed_tracker_connection(&app, "github", json!({"base_url": server.uri()})).await;

    let (status, _, error) = get_response(
        &app,
        &format!("/v1/connections/{connection_id}/issue?external_id=acme/app%2399"),
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "NOT_FOUND");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn connections_without_a_tracker_adapter_are_unsupported(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool);
    let connection_id = seed_tracker_connection(&app, "gitlab", json!({})).await;

    let (status, _, error) =
        get_response(&app, &format!("/v1/connections/{connection_id}/discover")).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["code"], "UNSUPPORTED_OPERATION");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn unknown_and_inactive_connections_cannot_serve_tracker_reads(pool: PgPool) {
    seed_owner(&pool).await;
    let app = tracker_app(pool.clone());
    let connection_id = seed_tracker_connection(&app, "github", json!({})).await;

    let (missing, _, missing_error) = get_response(
        &app,
        &format!("/v1/connections/{}/discover", Uuid::new_v4()),
    )
    .await;
    sqlx::query("UPDATE connections SET status = 'revoked'")
        .execute(&pool)
        .await
        .unwrap();
    let (revoked, _, revoked_error) =
        get_response(&app, &format!("/v1/connections/{connection_id}/discover")).await;

    assert_eq!(missing, StatusCode::NOT_FOUND);
    assert_eq!(missing_error["code"], "NOT_FOUND");
    assert_eq!(revoked, StatusCode::CONFLICT);
    assert_eq!(revoked_error["code"], "CONFLICT");
}

#[tokio::test]
async fn tracker_reads_reject_malformed_queries_before_touching_storage() {
    let app = offline_app();
    let id = Uuid::new_v4();
    let paths = [
        format!("/v1/connections/{id}/issues"),
        format!("/v1/connections/{id}/issues?target=%20"),
        format!("/v1/connections/{id}/issues?target=acme/app&state=bogus"),
        format!("/v1/connections/{id}/issues?target=acme/app&limit=0"),
        format!("/v1/connections/{id}/issues?target=acme/app&cursor=%20"),
        format!("/v1/connections/{id}/issue"),
        format!("/v1/connections/{id}/issue?external_id=%20"),
        format!("/v1/connections/{id}/discover?limit=0"),
        format!("/v1/connections/{id}/discover?limit=abc"),
    ];

    for path in paths {
        let (status, _, error) = get_response(&app, &path).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{path}");
    }
}

#[tokio::test]
async fn the_default_policy_rejects_connections_that_target_private_hosts() {
    let app = offline_app();

    for base_url in [
        "http://github.example.com",
        "https://127.0.0.1",
        "https://169.254.169.254",
    ] {
        let (status, error) = post(
            &app,
            "/v1/connections",
            Some(&Uuid::new_v4().to_string()),
            json!({
                "name": "bad",
                "owner": {"owner_type": "organization", "owner_id": Uuid::nil()},
                "provider": "github",
                "auth_method": "personal_access_token",
                "provider_config": {"base_url": base_url},
                "credential": "token",
            }),
        )
        .await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{base_url}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{base_url}");
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn logs_attribute_a_request_and_outlive_the_resource(pool: PgPool) {
    let app = app(pool);
    let response = app
        .clone()
        .oneshot(
            Request::post("/v1/organizations")
                .header(header::CONTENT_TYPE, "application/json")
                .header("Idempotency-Key", "create-organization")
                // A request cannot name who acts: the header is ignored.
                .header("x-magentos-user", Uuid::new_v4().to_string())
                .header("x-request-id", "request-1")
                .body(Body::from(json!({"name": "org"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let organization: Value = serde_json::from_slice(&body).unwrap();
    let id = organization["id"].as_str().unwrap();

    let (status, log) = get(&app, "/v1/logs?request_id=request-1").await;
    assert_eq!(status, StatusCode::OK);
    let entry = &log["entries"][0];
    assert_eq!(entry["table"], "organizations");
    assert_eq!(entry["change"], "insert");
    // The operator token names no user, so the change is attributed to no one.
    assert!(entry["actor"].is_null(), "{entry}");
    assert_eq!(entry["actor_kind"], "operator");
    assert_eq!(entry["operation"], "organizations.create");
    assert_eq!(entry["delta"]["name"]["after"], "org");

    let (status, shown) = get(&app, &format!("/v1/logs/{}", entry["id"])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&shown, entry);

    let response = app
        .clone()
        .oneshot(
            Request::delete(format!("/v1/organizations/{id}"))
                .header("Idempotency-Key", "delete")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let (status, log) = get(&app, &format!("/v1/logs/organization/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(log["entries"].as_array().unwrap().len(), 2);
    assert_eq!(log["entries"][0]["change"], "delete");
    assert!(log["next_before"].is_null());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_missing_log_entry_is_not_found(pool: PgPool) {
    let (status, body) = get(&app(pool), "/v1/logs/999").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "NOT_FOUND");
}

#[tokio::test]
async fn log_reads_are_validated_before_storage() {
    let app = offline_app();
    let id = Uuid::new_v4();

    for path in [
        "/v1/logs?limit=0".to_owned(),
        format!("/v1/logs/task/{id}?limit=0"),
    ] {
        let (status, body) = get(&app, &path).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(body["code"], "VALIDATION_FAILED", "{path}");
    }
}

async fn put(app: &Router, path: &str, key: Option<&str>, body: Value) -> (StatusCode, Value) {
    let mut request = Request::put(path).header(header::CONTENT_TYPE, "application/json");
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

/// Registers a public Git connection owned by `project_id` and returns its id.
async fn seed_project_connection(app: &Router, project_id: &Value, name: &str) -> String {
    let (status, connection) = post(
        app,
        "/v1/connections",
        Some(&Uuid::new_v4().to_string()),
        json!({
            "name": name,
            "owner": {"owner_type": "project", "owner_id": project_id},
            "provider": "generic_git",
            "auth_method": "public",
            "provider_config": {},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connection}");
    connection["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_can_be_pointed_at_another_connection(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, old_connection, repository_id) = seed_repository(&app).await;
    let new_connection = seed_project_connection(&app, &json!(project_id), "replacement").await;
    let path = format!("/v1/repositories/{repository_id}/connection");
    let body = json!({"connection_id": new_connection});

    let (status, repository) = put(&app, &path, Some("switch"), body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{repository}");
    assert_eq!(repository["connection_id"], new_connection);
    let (_, shown) = get(&app, &format!("/v1/repositories/{repository_id}")).await;
    assert_eq!(shown["connection_id"], new_connection);

    // The change log keeps both connections, and the old one's history shows the switch.
    let (_, log) = get(
        &app,
        &format!("/v1/logs/connection/{old_connection}?operation=repositories.set_connection"),
    )
    .await;
    let entry = &log["entries"][0];
    assert_eq!(entry["table"], "repositories");
    assert_eq!(entry["record_key"], repository_id);
    assert_eq!(entry["delta"]["connection_id"]["before"], old_connection);
    assert_eq!(entry["delta"]["connection_id"]["after"], new_connection);

    // A retry with the same key replays the result without a second change.
    let (status, replayed) = put(&app, &path, Some("switch"), body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed, repository);
    let (_, log) = get(
        &app,
        &format!("/v1/logs/repository/{repository_id}?operation=repositories.set_connection"),
    )
    .await;
    assert_eq!(log["entries"].as_array().unwrap().len(), 1);

    // `null` detaches the repository.
    let (status, detached) = put(&app, &path, Some("detach"), json!({"connection_id": null})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(detached["connection_id"].is_null());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_refuses_a_connection_its_project_cannot_use(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, connection_id, repository_id) = seed_repository(&app).await;
    let (_, other_project) = post(&app, "/v1/projects", Some("other"), project_body("beta")).await;
    let foreign = seed_project_connection(&app, &other_project["id"], "foreign").await;
    let path = format!("/v1/repositories/{repository_id}/connection");

    let (status, error) = put(
        &app,
        &path,
        Some("foreign"),
        json!({"connection_id": foreign}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "CONFLICT");

    let (status, error) = put(
        &app,
        &path,
        Some("unknown"),
        json!({"connection_id": Uuid::new_v4()}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "NOT_FOUND");

    let (status, error) = put(
        &app,
        &format!("/v1/repositories/{}/connection", Uuid::new_v4()),
        Some("missing"),
        json!({"connection_id": connection_id}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "NOT_FOUND");

    let (_, shown) = get(&app, &format!("/v1/repositories/{repository_id}")).await;
    assert_eq!(shown["connection_id"], connection_id, "nothing changed");
}

#[tokio::test]
async fn repository_connection_requests_are_validated_before_storage() {
    let app = offline_app();
    let path = format!("/v1/repositories/{}/connection", Uuid::new_v4());

    for (key, body) in [
        (None, json!({"connection_id": null})),
        (Some("key"), json!({})),
        (Some("key"), json!({"connection_id": "not-a-uuid"})),
        (
            Some("key"),
            json!({"connection_id": null, "project_id": Uuid::new_v4()}),
        ),
    ] {
        let (status, error) = put(&app, &path, key, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{body}");
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_waits_on_its_dependencies_before_an_agent_may_claim_it(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, _, repository_id) = seed_repository(&app).await;
    let mut ids = Vec::new();
    for title in ["schema", "api"] {
        let (_, task) = post(
            &app,
            "/v1/tasks",
            Some(title),
            json!({"repository_id": repository_id, "title": title, "base_sha": "a".repeat(40)}),
        )
        .await;
        ids.push(task["id"].as_str().unwrap().to_owned());
    }
    let (schema, api) = (&ids[0], &ids[1]);
    let edge = format!("/v1/tasks/{api}/dependencies/{schema}");
    let (status, added) = send(&app, Method::PUT, &edge, None, Some("depend"), None).await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let (status, _) = send(
        &app,
        Method::PUT,
        &format!("/v1/tasks/{schema}/dependencies/{api}"),
        None,
        Some("cycle"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "a cycle is refused");

    let (_, listed) = get(&app, &format!("/v1/dependencies?project_id={project_id}")).await;
    assert_eq!(
        listed["dependencies"][0]["depends_on_task_id"],
        schema.as_str()
    );
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 2);

    let (_, token) = agent_token(&app, &project_id, "builder").await;
    let (status, error) = post_as(
        &app,
        &token,
        &format!("/v1/tasks/{api}/claim"),
        "claim",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("waits on dependencies"),
        "{error}"
    );
    let (status, _) = send(
        &app,
        Method::GET,
        "/v1/dependencies",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(&app, Method::DELETE, &edge, None, Some("undepend"), None).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_event_history_pages_through_the_envelopes_the_bus_carries(pool: PgPool) {
    let app = app(pool.clone());
    seed_owner(&pool).await;
    let (project_id, _, _) = seed_repository(&app).await;
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(recorded >= 2, "the seed records several events");

    let (status, first) = get(&app, "/v1/events?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["events"].as_array().unwrap().len(), 1);
    assert_eq!(first["has_more"], true);
    let event = &first["events"][0];
    assert_eq!(event["specversion"], "1.0");
    assert_eq!(event["source"], "/io.magentos/control-plane");
    assert!(event["type"].as_str().unwrap().starts_with("io.magentos."));

    let mut seen = 0;
    let mut after = 0;
    loop {
        let (status, page) = get(&app, &format!("/v1/events?after={after}&limit=1")).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let ids: Vec<i64> = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["id"].as_str().unwrap().parse().unwrap())
            .collect();
        assert!(ids.iter().all(|id| *id > after), "{ids:?} after {after}");
        seen += ids.len();
        after = page["next_after"].as_i64().unwrap();
        if page["has_more"] == false {
            break;
        }
    }
    assert_eq!(i64::try_from(seen).unwrap(), recorded);
    let (_, end) = get(&app, &format!("/v1/events?after={after}")).await;
    assert_eq!(end["events"], json!([]));
    assert_eq!(
        end["next_after"], after,
        "an empty page resumes where it was"
    );

    let (status, _) = get(&app, "/v1/events?after=-1").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, agent) = agent_token(&app, &project_id, "reader").await;
    let (status, _) = get_as(&app, &agent, "/v1/events").await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "agents never read the history"
    );
}
