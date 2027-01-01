//! `magentos-mcp --transport http` with browser sign-in configured: an agent
//! key keeps working, the access token of a delegated agent works too, and a
//! client that has neither is told where to sign in.

use std::sync::Arc;

use magentos_auth_token::{
    AccessTokenVerifier,
    testing::{TEST_ISSUER, TestIssuer},
};
use magentos_contracts::ProjectId;
use magentos_mcp::{
    config::api_client,
    streamable_http::{SignIn, router},
};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const RESOURCE: &str = "https://mcp.example.test/mcp";
const ISSUER: &str = "http://identity.test/identity";

async fn start(issuer: &Arc<TestIssuer>) -> String {
    let api = api_client(&Url::parse("http://127.0.0.1:9/").unwrap(), None)
        .expect("a client for an unreachable API builds");
    let sign_in = SignIn::with_verifier(
        AccessTokenVerifier::with_key_source(TEST_ISSUER, issuer.clone()),
        &Url::parse(ISSUER).unwrap(),
        &Url::parse(RESOURCE).unwrap(),
    );
    let app = router(api, &[], Some(Arc::new(sign_in)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

fn initialize() -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "sign-in-test", "version": "0"},
        },
    })
}

async fn call(base: &str, authorization: Option<&str>) -> reqwest::Response {
    let mut request = reqwest::Client::new()
        .post(format!("{base}/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .json(&initialize());
    if let Some(authorization) = authorization {
        request = request.header("Authorization", authorization);
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn a_client_without_a_token_is_told_where_to_sign_in() {
    let issuer = TestIssuer::new();
    let base = start(&issuer).await;

    let response = call(&base, None).await;

    assert_eq!(response.status(), 401);
    assert_eq!(
        response.headers()["www-authenticate"],
        "Bearer resource_metadata=\"https://mcp.example.test/.well-known/oauth-protected-resource\""
    );
}

#[tokio::test]
async fn the_access_token_of_a_delegated_agent_is_accepted() {
    let issuer = TestIssuer::new();
    let base = start(&issuer).await;
    let token =
        issuer.delegated_agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()), Uuid::new_v4());

    let response = call(&base, Some(&format!("Bearer {token}"))).await;

    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn an_agent_key_still_works_beside_sign_in() {
    let issuer = TestIssuer::new();
    let base = start(&issuer).await;

    let response = call(&base, Some("Bearer mag_abcdefgh_0123456789")).await;

    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn tokens_that_are_not_an_agents_or_not_valid_are_refused_with_a_challenge() {
    let issuer = TestIssuer::new();
    let other = TestIssuer::new();
    let base = start(&issuer).await;
    let user = issuer.user_token(Uuid::new_v4());
    let operator = issuer.operator_token();
    let foreign =
        other.delegated_agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()), Uuid::new_v4());
    // An agent's ordinary token is not limited to the MCP tools, so the
    // server does not take it as the token of a connected client.
    let unscoped = issuer.agent_token(Uuid::new_v4(), ProjectId(Uuid::new_v4()));

    for token in [
        user,
        operator,
        foreign,
        unscoped,
        "eyJhbGciOiJFZERTQSJ9.e30.c2ln".to_owned(),
    ] {
        let response = call(&base, Some(&format!("Bearer {token}"))).await;

        assert_eq!(response.status(), 401, "{token}");
        let challenge = response.headers()["www-authenticate"]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(challenge.contains("resource_metadata="), "{challenge}");
        assert!(challenge.contains("error=\"invalid_token\""), "{challenge}");
        let body = response.text().await.unwrap();
        assert!(!body.contains(&token), "the refusal repeats the token");
    }
}

#[tokio::test]
async fn the_protected_resource_names_the_authorization_server() {
    let issuer = TestIssuer::new();
    let base = start(&issuer).await;

    for path in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
    ] {
        let document: Value = reqwest::get(format!("{base}{path}"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        assert_eq!(document["resource"], RESOURCE, "{path}");
        assert_eq!(document["authorization_servers"], json!([ISSUER]), "{path}");
    }
}
