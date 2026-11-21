//! `magentos-mcp --transport http`: the scenarios of `suite` over Streamable
//! HTTP, with every agent of a test on one shared server, plus what only this
//! transport has: the token check, and identity per request instead of per
//! process.

mod suite;

use std::time::Duration;

use serde_json::{Value, json};
use sqlx::PgPool;
use suite::{HttpServer, OPERATOR_TOKEN, Transport, World, post};

/// The transport every scenario of `suite` runs over in this test binary.
const TRANSPORT: Transport = Transport::Http;

/// A server whose API is unreachable: enough for what the front door refuses
/// before any tool runs.
async fn server_without_api() -> HttpServer {
    HttpServer::start("http://127.0.0.1:9").await
}

fn initialize() -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "http-test", "version": "0"},
        },
    })
}

#[tokio::test]
async fn a_request_without_an_agent_token_is_refused_before_any_tool_runs() {
    let server = server_without_api().await;
    let client = reqwest::Client::new();

    for authorization in [
        None,
        Some("Bearer"),
        Some("Bearer "),
        Some("Basic bWFnX2FiYzoxMjM="),
        Some("mag_not_a_scheme"),
        Some("Bearer operator-token-0123456789abcdef-0123456789"),
        Some("Bearer mag_has a space"),
    ] {
        let mut request = client
            .post(&server.url)
            .header("Accept", "application/json, text/event-stream")
            .json(&initialize());
        if let Some(authorization) = authorization {
            request = request.header("Authorization", authorization);
        }

        let response = request.send().await.unwrap();

        assert_eq!(response.status(), 401, "{authorization:?}");
        assert_eq!(response.headers()["www-authenticate"], "Bearer");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "UNAUTHENTICATED", "{authorization:?}");
        assert_eq!(body["retryable"], false);
        // The refusal never repeats the credential it was given.
        let secret = authorization
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|secret| !secret.is_empty());
        if let Some(secret) = secret {
            assert!(
                !body.to_string().contains(secret),
                "{authorization:?}: {body}"
            );
        }
    }
    assert!(!server.log().await.contains("operator-token"));
}

#[tokio::test]
async fn every_method_on_the_endpoint_needs_the_token() {
    let server = server_without_api().await;
    let client = reqwest::Client::new();

    for method in [
        reqwest::Method::GET,
        reqwest::Method::POST,
        reqwest::Method::DELETE,
    ] {
        let response = client
            .request(method.clone(), &server.url)
            .send()
            .await
            .unwrap();

        assert_eq!(response.status(), 401, "{method}");
    }
}

#[tokio::test]
async fn the_health_check_needs_no_token_and_calls_nothing() {
    let server = server_without_api().await;
    let health = server.url.replace("/mcp", "/healthz");

    let response = reqwest::get(&health).await.unwrap();

    assert_eq!(response.status(), 204);
}

#[tokio::test]
async fn there_is_no_server_push_stream_to_open() {
    let server = server_without_api().await;

    let response = reqwest::Client::new()
        .get(&server.url)
        .bearer_auth("mag_0123456789abcdef")
        .header("Accept", "text/event-stream")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 405);
}

#[tokio::test]
async fn a_request_for_another_host_is_refused() {
    let server = server_without_api().await;

    let response = reqwest::Client::new()
        .post(&server.url)
        .header("Host", "evil.example")
        .header("Accept", "application/json, text/event-stream")
        .bearer_auth("mag_0123456789abcdef")
        .json(&initialize())
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 403);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn each_request_acts_as_the_agent_that_sent_it(pool: PgPool) {
    let world = World::new(pool).await;
    let mut a = world.agent(&world.token_a).await;
    let mut b = world.agent(&world.token_b).await;
    let task = world.task_id.as_str();

    // The two sessions interleave on one server; whoever claims holds the lease.
    a.call("task_claim", json!({"task_id": task})).await.ok();
    let seen_by_b = b.call("task_get", json!({"task_id": task})).await.ok();
    assert_eq!(seen_by_b["lease"]["holder_id"], world.agent_a);
    a.call("task_release", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();
    b.call("task_claim", json!({"task_id": task})).await.ok();
    let seen_by_a = a.call("task_get", json!({"task_id": task})).await.ok();
    assert_eq!(seen_by_a["lease"]["holder_id"], world.agent_b);

    // The log shows the server handled both agents and kept neither token.
    let log = world.http_server().await.log().await;
    assert!(!log.contains(&world.token_a), "{log}");
    assert!(!log.contains(&world.token_b), "{log}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn many_concurrent_calls_never_cross_identities(pool: PgPool) {
    let world = World::new(pool).await;
    let task = world.task_id.as_str();
    let mut a = world.agent(&world.token_a).await;
    a.call("task_claim", json!({"task_id": task})).await.ok();
    let epoch = 1;

    // While `a` keeps renewing its own lease, `b` hammers the same task: every
    // renewal of `a` must succeed as `a`, and every attempt of `b` must be
    // refused as `b`, never the other way round.
    let renewals = async {
        for _ in 0..15 {
            let outcome = a
                .call("task_renew", json!({"task_id": task, "lease_epoch": epoch}))
                .await;
            assert!(!outcome.is_error, "{:?}", outcome.value);
        }
    };
    let intruder = async {
        let mut b = world.agent(&world.token_b).await;
        for _ in 0..15 {
            let outcome = b
                .call("task_renew", json!({"task_id": task, "lease_epoch": epoch}))
                .await;
            assert!(outcome.is_error, "b renewed a's lease: {:?}", outcome.value);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::join!(renewals, intruder);

    let detail = a.call("task_get", json!({"task_id": task})).await.ok();
    assert_eq!(detail["lease"]["holder_id"], world.agent_a);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_session_id_grants_no_identity(pool: PgPool) {
    let world = World::new(pool).await;
    let server = world.http_server().await;
    let client = reqwest::Client::new();
    let mut a = world.agent(&world.token_a).await;
    a.call("task_claim", json!({"task_id": world.task_id}))
        .await
        .ok();

    // `b` sends a session header, whatever it might name: it is still `b`.
    let response = client
        .post(&server.url)
        .bearer_auth(&world.token_b)
        .header("Accept", "application/json, text/event-stream")
        .header("Mcp-Session-Id", "a-session-of-agent-a")
        .json(&json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {
                "name": "task_renew",
                "arguments": {"task_id": world.task_id, "lease_epoch": 1},
            },
        }))
        .send()
        .await
        .unwrap();

    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(
        !body.contains("\"isError\":false"),
        "b renewed a's lease: {status} {body}"
    );
    let detail = a
        .call("task_get", json!({"task_id": world.task_id}))
        .await
        .ok();
    assert_eq!(detail["lease"]["holder_id"], world.agent_a);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_operator_token_is_refused_even_when_the_api_would_know_it(pool: PgPool) {
    let world = World::new(pool).await;
    let server = world.http_server().await;

    let response = post(
        &reqwest::Client::new(),
        &server.url,
        OPERATOR_TOKEN,
        &initialize(),
    )
    .await;

    assert_eq!(response.status(), 401);
}
