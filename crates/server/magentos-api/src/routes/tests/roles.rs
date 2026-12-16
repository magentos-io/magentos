//! Roles over HTTP: who may define them, give them, and take them back.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{agents::world, post, provision_user, send, test_identity};

async fn person(pool: &PgPool, name: &str) -> (String, String) {
    let id = provision_user(pool, name).await;
    let token = test_identity().user_token(Uuid::parse_str(&id).unwrap());
    (id, token)
}

async fn give(app: &axum::Router, token: &str, key: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        "/v1/role-bindings",
        Some(token),
        Some(key),
        Some(body),
    )
    .await
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_owner_gives_on_their_project_only_what_they_hold(pool: PgPool) {
    let world = world(pool.clone()).await;
    let app = &world.app;
    let project = &world.project_id;
    let (alice, alice_token) = person(&pool, "alice").await;
    let (bob, bob_token) = person(&pool, "bob").await;
    let (carol, _) = person(&pool, "carol").await;

    let owner = json!({"role": "owner", "user_id": alice, "project_id": project});
    let (status, missing) = post(app, "/v1/role-bindings", None, owner.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    let (status, binding) = post(app, "/v1/role-bindings", Some("owner"), owner.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{binding}");
    assert_eq!(binding["role"], "owner");
    let (status, replay) = post(app, "/v1/role-bindings", Some("owner"), owner.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay["id"], binding["id"]);
    let (status, again) = post(app, "/v1/role-bindings", Some("owner-again"), owner).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");

    let (status, me) = send(app, Method::GET, "/v1/me", Some(&alice_token), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        me["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("io.magentos.role.manage")),
        "{me}"
    );

    let member = json!({"role": "member", "user_id": bob, "project_id": project});
    let (status, bobs) = give(app, &alice_token, "member", member).await;
    assert_eq!(status, StatusCode::CREATED, "{bobs}");
    assert_eq!(bobs["created_by"], json!(alice));

    let (status, watcher) = post(
        app,
        "/v1/roles",
        Some("watcher"),
        json!({"name": "watcher", "permissions": ["io.magentos.attempt.watch_any"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{watcher}");
    let (status, refused) = give(
        app,
        &alice_token,
        "watcher",
        json!({"role": watcher["role"], "user_id": bob, "project_id": project}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("io.magentos.attempt.watch_any"),
        "{refused}"
    );

    let (status, _) = give(
        app,
        &bob_token,
        "viewer",
        json!({"role": "viewer", "user_id": carol, "project_id": project}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member gives no role");

    let elsewhere = Uuid::new_v4();
    let (status, _) = give(
        app,
        &alice_token,
        "elsewhere",
        json!({"role": "viewer", "user_id": carol, "project_id": elsewhere}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an unknown project is refused"
    );
    let (status, _) = post(
        app,
        "/v1/role-bindings",
        Some("elsewhere"),
        json!({"role": "viewer", "user_id": carol, "project_id": elsewhere}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "unless one may give anywhere"
    );

    let (status, _) = send(
        app,
        Method::POST,
        "/v1/roles",
        Some(&alice_token),
        Some("define"),
        Some(json!({"name": "mine", "permissions": ["io.magentos.task.read"]})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "custom roles are the deployment's"
    );

    let alices = binding["id"].as_str().unwrap();
    let (status, _) = send(
        app,
        Method::DELETE,
        &format!("/v1/role-bindings/{alices}"),
        Some(&bob_token),
        Some("take-back"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let bobs_id = bobs["id"].as_str().unwrap();
    let (status, taken) = send(
        app,
        Method::DELETE,
        &format!("/v1/role-bindings/{bobs_id}"),
        Some(&alice_token),
        Some("take-back"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{taken}");

    let (status, roles) = send(app, Method::GET, "/v1/roles", Some(&bob_token), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(roles["roles"].as_array().unwrap().len(), 5);

    let (status, _) = give(
        app,
        &world.token,
        "agent",
        json!({"role": "viewer", "user_id": carol, "project_id": project}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "agents give no role");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_owner_shares_their_agent_and_strangers_do_not_see_it(pool: PgPool) {
    let world = world(pool.clone()).await;
    let app = &world.app;
    let (alice, alice_token) = person(&pool, "alice").await;
    let (bob, bob_token) = person(&pool, "bob").await;
    let (_, carol_token) = person(&pool, "carol").await;
    let alice_admin = test_identity().admin_token(Uuid::parse_str(&alice).unwrap());

    let (status, agent) = send(
        app,
        Method::POST,
        &format!("/v1/projects/{}/agents", world.project_id),
        Some(&alice_admin),
        Some("agent"),
        Some(json!({"name": "alices"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{agent}");
    assert_eq!(agent["owner_id"], json!(alice));

    let (status, shared) = give(
        app,
        &alice_token,
        "share",
        json!({"role": "member", "user_id": bob, "agent_id": agent["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{shared}");
    let (status, _) = give(
        app,
        &bob_token,
        "reshare",
        json!({"role": "member", "user_id": bob, "agent_id": agent["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only the owner shares it");

    let path = format!(
        "/v1/role-bindings?agent_id={}",
        agent["id"].as_str().unwrap()
    );
    for (token, seen) in [(&bob_token, 1), (&alice_token, 1), (&carol_token, 0)] {
        let (status, listed) = send(app, Method::GET, &path, Some(token), None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            listed["bindings"].as_array().unwrap().len(),
            seen,
            "{listed}"
        );
    }

    let (status, unowned) = post(
        app,
        &format!("/v1/projects/{}/agents", world.project_id),
        Some("unowned"),
        json!({"name": "shared"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, refused) = post(
        app,
        "/v1/role-bindings",
        Some("share-unowned"),
        json!({"role": "member", "user_id": bob, "agent_id": unowned["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_custom_role_is_defined_changed_and_deleted_when_unused(pool: PgPool) {
    let world = world(pool.clone()).await;
    let app = &world.app;
    let (bob, _) = person(&pool, "bob").await;

    let (status, invalid) = post(
        app,
        "/v1/roles",
        Some("invalid"),
        json!({"name": "admin", "permissions": ["io.magentos.task.read"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    let (status, role) = post(
        app,
        "/v1/roles",
        Some("define"),
        json!({"name": "reviewer", "permissions": ["io.magentos.change.review"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let id = role["role"].as_str().unwrap();

    let (status, changed) = send(
        app,
        Method::PATCH,
        &format!("/v1/roles/{id}"),
        None,
        Some("change"),
        Some(json!({"description": "Reviews changes."})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["description"], "Reviews changes.");

    let (status, binding) = post(
        app,
        "/v1/role-bindings",
        Some("bind"),
        json!({"role": id, "user_id": bob, "project_id": world.project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{binding}");
    assert_eq!(binding["role_name"], "reviewer");
    let role_path = format!("/v1/roles/{id}");
    let delete = |key: &'static str| send(app, Method::DELETE, &role_path, None, Some(key), None);
    let (status, _) = delete("delete-1").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        app,
        Method::DELETE,
        &format!("/v1/role-bindings/{}", binding["id"].as_str().unwrap()),
        None,
        Some("unbind"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = delete("delete-2").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        app,
        Method::GET,
        &format!("/v1/roles/{id}"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
