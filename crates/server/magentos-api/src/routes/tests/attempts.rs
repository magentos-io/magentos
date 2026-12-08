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
