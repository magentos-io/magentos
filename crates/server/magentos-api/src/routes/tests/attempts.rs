//! Reporting and watching attempts over HTTP.

use super::*;

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn output_an_agent_reports_is_read_by_the_operator_only(pool: PgPool) {
    let world = super::agents::world(pool).await;
    let (_, token) = super::agent_token(&world.app, &world.project_id, "watched").await;
    let task = &world.task_id;
    let (status, lease) = send(
        &world.app,
        Method::POST,
        &format!("/v1/tasks/{task}/claim"),
        Some(&token),
        Some("claim"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let report = json!({
        "lease_epoch": lease["lease_epoch"],
        "activity": { "phase": "harness" },
        "lines": [{ "seq": 1, "source": "harness", "text": "hello", "at": "2026-01-01T00:00:00Z" }],
    });
    let (status, answer) = send(
        &world.app,
        Method::POST,
        &format!("/v1/tasks/{task}/reports"),
        Some(&token),
        None,
        Some(report),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let (status, page) = send(
        &world.app,
        Method::GET,
        &format!("/v1/tasks/{task}/output"),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["lines"][0]["text"], "hello");
    assert_eq!(page["lease_epoch"], lease["lease_epoch"]);

    let (status, live) = send(&world.app, Method::GET, "/v1/attempts", None, None, None).await;
    assert_eq!(status, StatusCode::OK, "{live}");
    assert_eq!(live["attempts"][0]["phase"], "harness");

    for path in [format!("/v1/tasks/{task}/output"), "/v1/attempts".into()] {
        let (status, _) = send(&world.app, Method::GET, &path, Some(&token), None, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }

    let path = format!("/v1/tasks/{task}/messages");
    let message = json!({ "lease_epoch": lease["lease_epoch"], "body": "try again" });
    let (status, _) = send(
        &world.app,
        Method::POST,
        &path,
        Some(&token),
        Some("m"),
        Some(message.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "agents send nothing");
    let (status, _) = send(
        &world.app,
        Method::POST,
        &path,
        None,
        None,
        Some(message.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a key is required");
    let (status, sent) = send(
        &world.app,
        Method::POST,
        &path,
        None,
        Some("m"),
        Some(message),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    assert_eq!(sent["state"], "queued");

    // A member who does not own the project sees nothing of it.
    let member = test_identity().user_token(Uuid::new_v4());
    let path = format!("/v1/tasks/{task}/output");
    let (status, _) = send(&world.app, Method::GET, &path, Some(&member), None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, live) = send(
        &world.app,
        Method::GET,
        "/v1/attempts",
        Some(&member),
        None,
        None,
    )
    .await;
    assert_eq!(live["attempts"], json!([]));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn draining_an_agent_is_idempotent_and_not_an_agents_to_ask(pool: PgPool) {
    let world = super::agents::world(pool).await;
    let (agent, token) = super::agent_token(&world.app, &world.project_id, "drained").await;
    let path = format!("/v1/agents/{agent}/commands");
    let drain = json!({ "command": "drain" });

    let (status, _) = send(
        &world.app,
        Method::POST,
        &path,
        Some(&token),
        Some("a"),
        Some(drain.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &world.app,
        Method::POST,
        &path,
        None,
        None,
        Some(drain.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a key is required");
    let key = Some("d");
    let (status, first) = send(
        &world.app,
        Method::POST,
        &path,
        None,
        key,
        Some(drain.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (_, replay) = send(&world.app, Method::POST, &path, None, key, Some(drain)).await;
    assert_eq!(replay, first);
    let resume = Some(json!({ "command": "resume" }));
    let (status, _) = send(&world.app, Method::POST, &path, None, key, resume).await;
    assert_eq!(status, StatusCode::CONFLICT, "the key was used for a drain");

    let (_, drains) = send(
        &world.app,
        Method::GET,
        "/v1/agent-drains",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(drains["agents"], json!([agent]));
}

/// Binds `role` on the tests' organization to a provisioned user, writing
/// the row directly. Returns the user's token.
async fn bound_on_organization(pool: &PgPool, name: &str, role: &str) -> String {
    let user = Uuid::parse_str(&super::provision_user(pool, name).await).unwrap();
    sqlx::query(
        "INSERT INTO role_bindings (id, user_id, role, organization_id) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::new_v4())
    .bind(user)
    .bind(role)
    .bind(Uuid::nil())
    .execute(pool)
    .await
    .unwrap();
    test_identity().user_token(user)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_role_on_the_organization_reaches_its_projects_and_no_further(pool: PgPool) {
    let world = super::agents::world(pool.clone()).await;
    let (agent, token) = super::agent_token(&world.app, &world.project_id, "watched").await;
    let task = &world.task_id;
    let (status, lease) = send(
        &world.app,
        Method::POST,
        &format!("/v1/tasks/{task}/claim"),
        Some(&token),
        Some("claim"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let report = json!({
        "lease_epoch": lease["lease_epoch"],
        "activity": { "phase": "harness" },
        "lines": [{ "seq": 1, "source": "harness", "text": "hello", "at": "2026-01-01T00:00:00Z" }],
    });
    let reports = format!("/v1/tasks/{task}/reports");
    let (status, _) = send(
        &world.app,
        Method::POST,
        &reports,
        Some(&token),
        None,
        Some(report),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let member = bound_on_organization(&pool, "member", "member").await;
    let viewer = bound_on_organization(&pool, "viewer", "viewer").await;
    let output = format!("/v1/tasks/{task}/output");
    let messages = format!("/v1/tasks/{task}/messages");
    let commands = format!("/v1/agents/{agent}/commands");

    // A member of the organization watches and steers its agents.
    let (status, page) = send(&world.app, Method::GET, &output, Some(&member), None, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["lines"][0]["text"], "hello");
    let (_, live) = send(
        &world.app,
        Method::GET,
        "/v1/attempts",
        Some(&member),
        None,
        None,
    )
    .await;
    assert_eq!(live["attempts"].as_array().map(Vec::len), Some(1), "{live}");
    let message = json!({ "lease_epoch": lease["lease_epoch"], "body": "try again" });
    let (status, sent) = send(
        &world.app,
        Method::POST,
        &messages,
        Some(&member),
        Some("m"),
        Some(message.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let drain = Some(json!({ "command": "drain" }));
    let (status, drained) = send(
        &world.app,
        Method::POST,
        &commands,
        Some(&member),
        Some("d"),
        drain,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{drained}");
    let (_, drains) = send(
        &world.app,
        Method::GET,
        "/v1/agent-drains",
        Some(&member),
        None,
        None,
    )
    .await;
    assert_eq!(drains["agents"], json!([agent]));
    let (_, me) = send(&world.app, Method::GET, "/v1/me", Some(&member), None, None).await;
    assert!(
        me["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("io.magentos.attempt.steer"))
    );

    // What the route checks on the whole deployment, a role on an
    // organization does not reach yet.
    let (status, _) = send(
        &world.app,
        Method::DELETE,
        &format!("/v1/tasks/{task}"),
        Some(&member),
        Some("x"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A viewer reads but neither watches nor steers.
    let (status, _) = send(&world.app, Method::GET, &output, Some(&viewer), None, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &world.app,
        Method::POST,
        &messages,
        Some(&viewer),
        Some("v"),
        Some(message),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, live) = send(
        &world.app,
        Method::GET,
        "/v1/attempts",
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!(live["attempts"], json!([]));
    let (status, _) = send(
        &world.app,
        Method::GET,
        &format!("/v1/tasks/{task}"),
        Some(&viewer),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_someone_registers_is_theirs(pool: PgPool) {
    let world = super::agents::world(pool.clone()).await;
    let alice = Uuid::parse_str(&super::provision_user(&pool, "alice").await).unwrap();
    let alice_token = test_identity().admin_token(alice);
    let carol = Uuid::parse_str(&super::provision_user(&pool, "carol").await).unwrap();
    let carol_token = test_identity().admin_token(carol);
    let member = bound_on_organization(&pool, "bob", "member").await;
    let project = &world.project_id;

    // Alice registers an agent: it is hers.
    let (status, agent) = send(
        &world.app,
        Method::POST,
        &format!("/v1/projects/{project}/agents"),
        Some(&alice_token),
        Some("register"),
        Some(json!({ "name": "alices" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{agent}");
    assert_eq!(agent["owner_id"], json!(alice));
    let agent_id = agent["id"].as_str().unwrap().to_owned();
    let key = format!("mag_{}", Uuid::new_v4().simple());
    test_identity().accept_agent_credential(
        &key,
        Uuid::parse_str(&agent_id).unwrap(),
        magentos_contracts::ProjectId(Uuid::parse_str(project).unwrap()),
    );
    let task = &world.task_id;
    let (status, lease) = send(
        &world.app,
        Method::POST,
        &format!("/v1/tasks/{task}/claim"),
        Some(&key),
        Some("claim"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let report = json!({
        "lease_epoch": lease["lease_epoch"],
        "activity": { "phase": "harness" },
        "lines": [{ "seq": 1, "source": "harness", "text": "private", "at": "2026-01-01T00:00:00Z" }],
    });
    let (status, _) = send(
        &world.app,
        Method::POST,
        &format!("/v1/tasks/{task}/reports"),
        Some(&key),
        None,
        Some(report),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let output = format!("/v1/tasks/{task}/output");
    let messages = format!("/v1/tasks/{task}/messages");
    let commands = format!("/v1/agents/{agent_id}/commands");
    let agents = format!("/v1/projects/{project}/agents");
    let message = json!({ "lease_epoch": lease["lease_epoch"], "body": "hi" });
    let listed = |answer: &Value, field: &str| {
        answer[field]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry == &json!(agent_id) || entry["id"] == json!(agent_id))
    };
    let live_agents = |answer: &Value| {
        answer["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|attempt| attempt["agent_id"] == json!(agent_id))
    };

    // Alice watches and steers it.
    let (status, page) = send(
        &world.app,
        Method::GET,
        &output,
        Some(&alice_token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["lines"][0]["text"], "private");
    let (status, _) = send(
        &world.app,
        Method::POST,
        &messages,
        Some(&alice_token),
        Some("alice-message"),
        Some(message.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // A member of its organization neither sees it nor reads its work.
    for path in [&output, &messages] {
        let (status, _) = send(&world.app, Method::GET, path, Some(&member), None, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (status, _) = send(
        &world.app,
        Method::POST,
        &commands,
        Some(&member),
        Some("bob-drain"),
        Some(json!({ "command": "drain" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, live) = send(
        &world.app,
        Method::GET,
        "/v1/attempts",
        Some(&member),
        None,
        None,
    )
    .await;
    assert!(!live_agents(&live), "{live}");
    let (_, list) = send(&world.app, Method::GET, &agents, Some(&member), None, None).await;
    assert!(!listed(&list, "agents"), "{list}");
    assert_eq!(
        list["agents"].as_array().map(Vec::len),
        Some(1),
        "the shared agent stays"
    );

    // Another administrator sees it and stops it, but reads and steers nothing.
    let (_, live) = send(
        &world.app,
        Method::GET,
        "/v1/attempts",
        Some(&carol_token),
        None,
        None,
    )
    .await;
    assert!(live_agents(&live), "{live}");
    let (_, list) = send(
        &world.app,
        Method::GET,
        &agents,
        Some(&carol_token),
        None,
        None,
    )
    .await;
    assert!(listed(&list, "agents"), "{list}");
    let (status, drained) = send(
        &world.app,
        Method::POST,
        &commands,
        Some(&carol_token),
        Some("carol-drain"),
        Some(json!({ "command": "drain" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{drained}");
    let (_, drains) = send(
        &world.app,
        Method::GET,
        "/v1/agent-drains",
        Some(&carol_token),
        None,
        None,
    )
    .await;
    assert!(listed(&drains, "agents"), "{drains}");
    let (_, drains) = send(
        &world.app,
        Method::GET,
        "/v1/agent-drains",
        Some(&member),
        None,
        None,
    )
    .await;
    assert!(!listed(&drains, "agents"), "{drains}");
    for path in [&output, &messages] {
        let (status, _) = send(
            &world.app,
            Method::GET,
            path,
            Some(&carol_token),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (status, _) = send(
        &world.app,
        Method::POST,
        &messages,
        Some(&carol_token),
        Some("carol-message"),
        Some(message),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
