//! HTTP-level tests for access and kits: who may call what, and the flow an
//! agent and an operator walk when a command needs the network.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    agent_token, app, bare_app, get, get_as, post, post_as, project_body, seed_owner,
    seed_repository, send,
};

#[tokio::test]
async fn every_access_and_kit_route_requires_a_bearer_token() {
    let app = bare_app(PgPool::connect_lazy("postgres://offline.invalid/magentos").unwrap());
    let id = Uuid::new_v4();
    let routes = [
        (Method::GET, "/v1/access/capabilities".to_owned()),
        (Method::POST, "/v1/access/can".to_owned()),
        (Method::GET, "/v1/access/grants".to_owned()),
        (Method::POST, "/v1/access/grants".to_owned()),
        (Method::DELETE, format!("/v1/access/grants/{id}")),
        (Method::GET, "/v1/access/requests".to_owned()),
        (Method::POST, "/v1/access/requests".to_owned()),
        (Method::GET, format!("/v1/access/requests/{id}")),
        (Method::POST, format!("/v1/access/requests/{id}/answer")),
        (Method::GET, "/v1/access/delegation".to_owned()),
        (Method::PUT, "/v1/access/delegation".to_owned()),
        (Method::GET, "/v1/kits/catalog".to_owned()),
        (Method::POST, "/v1/kits/reload".to_owned()),
        (Method::GET, "/v1/kits/settings".to_owned()),
        (Method::PUT, "/v1/kits/settings".to_owned()),
        (Method::GET, "/v1/kits/layers".to_owned()),
        (Method::POST, "/v1/kits/profile".to_owned()),
        (Method::GET, "/v1/kits/images".to_owned()),
        (Method::POST, "/v1/kits/images".to_owned()),
        (Method::POST, "/v1/kits/images/claim".to_owned()),
        (Method::GET, format!("/v1/kits/images/{id}")),
        (Method::POST, format!("/v1/kits/images/{id}/report")),
    ];

    for (method, path) in routes {
        let (status, error) = send(
            &app,
            method.clone(),
            &path,
            None,
            Some("key"),
            Some(json!({})),
        )
        .await;

        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_eq!(error["code"], "UNAUTHENTICATED", "{method} {path}");
    }
}

fn capabilities(me: &Value) -> Vec<String> {
    me["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn me_lists_what_each_caller_holds_from_the_registry(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, project) = post(&app, "/v1/projects", Some("p"), project_body("alpha")).await;
    let (_, key) = agent_token(&app, project["id"].as_str().unwrap(), "a").await;

    let (_, operator) = get(&app, "/v1/me").await;
    let (_, agent) = get_as(&app, &key, "/v1/me").await;

    let operator = capabilities(&operator);
    assert!(operator.contains(&"io.magentos.access.manage".to_owned()));
    assert!(operator.contains(&"io.magentos.kit.manage".to_owned()));
    let agent = capabilities(&agent);
    assert!(agent.contains(&"io.magentos.exec.run".to_owned()));
    assert!(agent.contains(&"io.magentos.access.request".to_owned()));
    assert!(
        !agent.contains(&"io.magentos.exec.network".to_owned()),
        "the network is not a default"
    );
    assert!(!agent.contains(&"io.magentos.access.manage".to_owned()));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_cannot_grant_set_kits_or_answer(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, project) = post(&app, "/v1/projects", Some("p"), project_body("alpha")).await;
    let (agent_id, key) = agent_token(&app, project["id"].as_str().unwrap(), "a").await;
    let id = Uuid::new_v4();

    for (method, path, body) in [
        (
            Method::POST,
            "/v1/access/grants".to_owned(),
            json!({"subject": {"kind": "agent", "id": agent_id}, "capability": "io.magentos.exec.any",
                   "scope": {"scope": "project", "id": project["id"]}, "ttl_seconds": 60}),
        ),
        (Method::DELETE, format!("/v1/access/grants/{id}"), json!({})),
        (
            Method::POST,
            format!("/v1/access/requests/{id}/answer"),
            json!({"answer": "deny"}),
        ),
        (
            Method::PUT,
            "/v1/access/delegation".to_owned(),
            json!({"scope": {"scope": "deployment", "id": null}, "enabled": true}),
        ),
        (
            Method::PUT,
            "/v1/kits/settings".to_owned(),
            json!({"scope": {"scope": "deployment", "id": null}, "settings": {}}),
        ),
        (Method::POST, "/v1/kits/reload".to_owned(), json!({})),
        (
            Method::POST,
            "/v1/kits/images".to_owned(),
            json!({"scope": {"scope": "deployment", "id": null}, "pack": "x"}),
        ),
    ] {
        let (status, error) = send(
            &app,
            method.clone(),
            &path,
            Some(&key),
            Some("k"),
            Some(body),
        )
        .await;

        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {error}");
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_asks_and_an_operator_approves_over_http(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, project) = post(&app, "/v1/projects", Some("p"), project_body("alpha")).await;
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (_, key) = agent_token(&app, &project_id, "a").await;
    let ask = json!({
        "capability": "io.magentos.exec.network",
        "params": {"hosts": ["pypi.org"]},
        "reason": "pip install needs the index",
    });

    let (status, refused) = post_as(&app, &key, "/v1/access/requests", "q-0", ask.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "requests are off: {refused}");

    let (status, _) = send(
        &app,
        Method::PUT,
        "/v1/access/delegation",
        None,
        Some("d"),
        Some(json!({"scope": {"scope": "deployment", "id": null}, "enabled": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, made) = post_as(&app, &key, "/v1/access/requests", "q-1", ask).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["status"], "pending");
    let request_id = made["id"].as_str().unwrap().to_owned();

    let (_, mine) = get_as(&app, &key, "/v1/access/requests").await;
    assert_eq!(mine["requests"].as_array().unwrap().len(), 1);
    let (_, all) = get(&app, "/v1/access/requests?status=pending").await;
    assert_eq!(all["requests"][0]["reason"], "pip install needs the index");

    let (status, answered) = post(
        &app,
        &format!("/v1/access/requests/{request_id}/answer"),
        Some("a-1"),
        json!({"answer": "approve", "ttl_seconds": 300}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    assert_eq!(answered["status"], "approved");

    let (_, can) = post_as(
        &app,
        &key,
        "/v1/access/can",
        "ignored",
        json!({"capability": "io.magentos.exec.network", "params": {"hosts": ["pypi.org"]},
               "scope": {"scope": "project", "id": project_id}}),
    )
    .await;
    assert_eq!(can["decision"]["allowed"], true);
    assert_eq!(can["decision"]["because"]["kind"], "grant");
    let (_, grants) = get(&app, "/v1/access/grants").await;
    assert_eq!(grants["grants"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_profile_follows_the_scopes_settings_and_checks_a_command(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, _, repository_id) = seed_repository(&app).await;
    let (_, key) = agent_token(&app, &project_id, "a").await;
    let profile = |check: Option<Vec<&str>>| json!({"repository": repository_id, "files": ["Cargo.toml"], "extensions": [".rs"], "check": check});

    let (_, catalog) = get(&app, "/v1/kits/catalog").await;
    assert!(
        catalog["packs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|pack| pack["id"] == "io.magentos.lang.rust")
    );

    let (status, off) = post_as(&app, &key, "/v1/kits/profile", "p", profile(None)).await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["profile"]["kits_enabled"], false);
    assert!(off["profile"]["pack"].is_null());

    let (status, saved) = send(
        &app,
        Method::PUT,
        "/v1/kits/settings",
        None,
        Some("s"),
        Some(json!({
            "scope": {"scope": "organization", "id": Uuid::nil()},
            "settings": {"enabled": true, "kits": {"io.magentos.lang.rust": {"enabled": true}}}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["version"], 1);

    let (_, allowed) = post_as(
        &app,
        &key,
        "/v1/kits/profile",
        "p",
        profile(Some(vec!["cargo", "test"])),
    )
    .await;
    assert_eq!(allowed["profile"]["pack"]["id"], "io.magentos.lang.rust");
    assert_eq!(allowed["verdict"]["verdict"], "allow");
    let (_, denied) = post_as(
        &app,
        &key,
        "/v1/kits/profile",
        "p",
        profile(Some(vec!["curl", "https://x.example"])),
    )
    .await;
    assert_eq!(denied["verdict"]["verdict"], "deny");

    let (status, widened) = send(
        &app,
        Method::PUT,
        "/v1/kits/settings",
        None,
        Some("w"),
        Some(json!({
            "scope": {"scope": "project", "id": project_id},
            "settings": {"exec_mode": "any"}
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "no scope above sets a mode, so the project is the first: {widened}"
    );

    let (_, layers) = get(
        &app,
        &format!("/v1/kits/layers?scope=repository&id={repository_id}"),
    )
    .await;
    assert_eq!(layers["layers"].as_array().unwrap().len(), 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_asks_only_about_repositories_of_its_own_project(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (_, _, repository_id) = seed_repository(&app).await;
    let (_, other) = post(&app, "/v1/projects", Some("other"), project_body("beta")).await;
    let (_, key) = agent_token(&app, other["id"].as_str().unwrap(), "a").await;

    let (status, error) = post_as(
        &app,
        &key,
        "/v1/kits/profile",
        "p",
        json!({"repository": repository_id}),
    )
    .await;

    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
}
