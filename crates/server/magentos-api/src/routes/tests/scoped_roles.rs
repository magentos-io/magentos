//! Roles held on one project or organization reach the routes that change
//! what sits there, and no further.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{agents::world, post, project_body, provision_user, send, test_identity};

async fn person(pool: &PgPool, name: &str) -> (String, String) {
    let id = provision_user(pool, name).await;
    let token = test_identity().user_token(Uuid::parse_str(&id).unwrap());
    (id, token)
}

async fn bind(app: &axum::Router, key: &str, body: Value) {
    let (status, binding) = post(app, "/v1/role-bindings", Some(key), body).await;
    assert_eq!(status, StatusCode::CREATED, "{binding}");
}

async fn call(
    app: &axum::Router,
    method: Method,
    path: &str,
    token: &str,
    key: &str,
    body: Option<Value>,
) -> StatusCode {
    send(app, method, path, Some(token), Some(key), body)
        .await
        .0
}

fn new_task(repository: &str) -> Value {
    json!({"repository_id": repository, "title": "more", "base_sha": "b".repeat(40)})
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_project_role_changes_that_project_only(pool: PgPool) {
    let world = world(pool.clone()).await;
    let app = &world.app;
    let (_, other) = post(app, "/v1/projects", Some("beta"), project_body("beta")).await;
    let other = other["id"].as_str().unwrap();
    let (member, member_token) = person(&pool, "mia").await;
    let (admin, admin_token) = person(&pool, "adam").await;
    bind(
        app,
        "member",
        json!({"role": "member", "user_id": member, "project_id": world.project_id}),
    )
    .await;
    bind(
        app,
        "admin",
        json!({"role": "admin", "user_id": admin, "project_id": world.project_id}),
    )
    .await;
    let task = format!("/v1/tasks/{}", world.task_id);

    // A member creates tasks in their project, and deletes none.
    let status = call(
        app,
        Method::POST,
        "/v1/tasks",
        &member_token,
        "t1",
        Some(new_task(&world.repository_id)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let status = call(app, Method::DELETE, &task, &member_token, "d1", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let status = call(
        app,
        Method::POST,
        "/v1/tasks",
        &member_token,
        "t2",
        Some(new_task(&Uuid::new_v4().to_string())),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an unknown repository is refused"
    );

    // An administrator of the project manages it, not its neighbour, and
    // creates no project of the organization.
    let status = call(
        app,
        Method::PATCH,
        &format!("/v1/projects/{}", world.project_id),
        &admin_token,
        "p1",
        Some(json!({"name": "renamed"})),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN);
    let status = call(
        app,
        Method::PATCH,
        &format!("/v1/projects/{other}"),
        &admin_token,
        "p2",
        Some(json!({"name": "renamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let status = call(
        app,
        Method::POST,
        "/v1/projects",
        &admin_token,
        "p3",
        Some(project_body("gamma")),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let status = call(app, Method::DELETE, &task, &admin_token, "d2", None).await;
    assert_ne!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_project_role_names_no_remote_the_api_fetches(pool: PgPool) {
    let world = world(pool.clone()).await;
    let app = &world.app;
    let (admin, admin_token) = person(&pool, "ada").await;
    bind(
        app,
        "admin",
        json!({"role": "admin", "user_id": admin, "project_id": world.project_id}),
    )
    .await;
    let repository = format!("/v1/repositories/{}", world.repository_id);

    let status = call(
        app,
        Method::PATCH,
        &repository,
        &admin_token,
        "r1",
        Some(json!({"required_approvals": 2})),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN, "the policy is the project's");
    let status = call(
        app,
        Method::PATCH,
        &repository,
        &admin_token,
        "r2",
        Some(json!({"git_remote_url": "https://attacker.example/x.git"})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the remote is fetched with the connection's credentials"
    );
    let status = call(
        app,
        Method::POST,
        "/v1/repositories",
        &admin_token,
        "r3",
        Some(json!({
            "project_id": world.project_id,
            "name": "inner",
            "git_remote_url": "file:///etc/",
            "default_ref": "main",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the API would fetch it");
    let status = call(
        app,
        Method::POST,
        &format!("/v1/organizations/{}/skills/import", Uuid::nil()),
        &admin_token,
        "s1",
        Some(json!({"connection_id": Uuid::new_v4(), "repository": "o/r"})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "imports read through a connection"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_organization_role_creates_its_projects(pool: PgPool) {
    let world = world(pool.clone()).await;
    let app = &world.app;
    let (admin, admin_token) = person(&pool, "olga").await;
    bind(
        app,
        "org-admin",
        json!({"role": "admin", "user_id": admin, "organization_id": Uuid::nil()}),
    )
    .await;

    let status = call(
        app,
        Method::POST,
        "/v1/projects",
        &admin_token,
        "p1",
        Some(project_body("gamma")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let user_owned = json!({"name": "mine", "owner": {"owner_type": "user", "owner_id": admin}});
    let status = call(
        app,
        Method::POST,
        "/v1/projects",
        &admin_token,
        "p2",
        Some(user_owned),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "only the deployment places projects outside organizations"
    );
    let status = call(
        app,
        Method::POST,
        "/v1/organizations",
        &admin_token,
        "o1",
        Some(json!({"name": "new"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
