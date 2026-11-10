//! The typed calls against a mock API: what they send and how they report
//! errors.

use std::time::Duration;

use magentos_client::{ApiClient, ClientError};
use magentos_contracts::{ACTOR_HEADER, ClaimTaskRequest, ResourceKind, TaskId};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{body_json, header, method, path, query_param},
};

const TOKEN: &str = "mag_test_0123456789";

fn client(url: &str) -> ApiClient {
    ApiClient::builder(Url::parse(url).unwrap())
        .token(TOKEN)
        .build()
        .unwrap()
}

fn claim() -> ClaimTaskRequest {
    ClaimTaskRequest {
        requested_lease_seconds: 300,
    }
}

#[tokio::test]
async fn every_api_error_code_reaches_the_caller_unchanged() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    let api = client(&server.uri());

    for (status, code, retryable) in [
        (400, "VALIDATION_FAILED", false),
        (401, "UNAUTHENTICATED", false),
        (403, "FORBIDDEN", false),
        (404, "NOT_FOUND", false),
        (409, "CONFLICT", false),
        (409, "STALE_LEASE", false),
        (409, "IDEMPOTENCY_KEY_REUSED", false),
        (422, "UNSUPPORTED_OPERATION", false),
        (500, "INTERNAL_ERROR", true),
        (502, "PROVIDER_ERROR", true),
        (503, "PROVIDER_RATE_LIMITED", true),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .and(path(format!("/v1/tasks/{}", task.0)))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                "code": code,
                "message": format!("{code} happened"),
                "retryable": retryable,
            })))
            .mount(&server)
            .await;

        let error = api.get_task(task).await.unwrap_err();

        assert_eq!(error.code, code);
        assert_eq!(error.message, format!("{code} happened"));
        assert_eq!(error.retryable, retryable, "{code}");
        assert_eq!(error.http_status, Some(status), "{code}");
        assert_eq!(error.idempotency_key, None, "a read has no key");
    }
}

#[tokio::test]
async fn a_mutation_sends_the_token_and_key_and_reports_the_key_on_failure() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{}/claim", task.0)))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .and(header("idempotency-key", "claim-1"))
        .and(header("x-request-id", "claim-1"))
        .and(body_json(json!({"requested_lease_seconds": 300})))
        .respond_with(
            ResponseTemplate::new(503)
                .insert_header("retry-after", "7")
                .set_body_json(json!({
                    "code": "PROVIDER_RATE_LIMITED",
                    "message": "slow down",
                    "retryable": true,
                })),
        )
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server.uri())
        .claim_task(task, &claim(), "claim-1")
        .await
        .unwrap_err();

    assert_eq!(error.code, "PROVIDER_RATE_LIMITED");
    assert_eq!(error.retry_after_seconds, Some(7));
    assert_eq!(error.idempotency_key.as_deref(), Some("claim-1"));
}

#[tokio::test]
async fn an_unreachable_api_is_a_retryable_uncertain_outcome() {
    // Bind and drop a listener so the port is very likely closed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let api = client(&format!("http://127.0.0.1:{port}"));

    let error = api
        .claim_task(TaskId(Uuid::new_v4()), &claim(), "claim-1")
        .await
        .unwrap_err();

    assert_eq!(error.code, "API_UNREACHABLE");
    assert!(error.retryable);
    assert_eq!(error.http_status, None);
    assert_eq!(error.idempotency_key.as_deref(), Some("claim-1"));
    assert!(error.message.ends_with("the outcome is unknown"), "{error}");
    assert!(!error.message.contains(TOKEN));
}

#[tokio::test]
async fn a_call_past_the_timeout_counts_as_unanswered() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("GET"))
        .and(path(format!("/v1/tasks/{}", task.0)))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;
    let api = ApiClient::builder(Url::parse(&server.uri()).unwrap())
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap();

    let error = api.get_task(task).await.unwrap_err();

    assert_eq!(error.code, "API_UNREACHABLE");
    assert_eq!(error.message, "the Magentos API did not answer in time");
    assert!(error.retryable);
}

#[tokio::test]
async fn an_answer_without_an_error_envelope_is_an_internal_error() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("GET"))
        .and(path(format!("/v1/tasks/{}", task.0)))
        .respond_with(ResponseTemplate::new(502).set_body_string("<html>bad gateway</html>"))
        .mount(&server)
        .await;

    let error = client(&server.uri()).get_task(task).await.unwrap_err();

    assert_eq!(error.code, "INTERNAL_ERROR");
    assert_eq!(error.http_status, Some(502));
    assert!(error.retryable, "a gateway error may pass");
}

#[tokio::test]
async fn listing_changes_names_the_task_in_the_query() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("GET"))
        .and(path("/v1/changes"))
        .and(query_param("task_id", task.0.to_string().as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"changes": []})))
        .expect(1)
        .mount(&server)
        .await;

    let listed = client(&server.uri()).list_changes(task).await.unwrap();

    assert!(listed.changes.is_empty());
}

#[tokio::test]
async fn listing_tags_reads_the_resource_by_its_singular_name() {
    let server = MockServer::start().await;
    let task = Uuid::new_v4();
    Mock::given(method("GET"))
        .and(path(format!("/v1/tags/task/{task}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tags": [
            {"key": "team", "value": "payments", "created_at": "2026-11-10T14:00:00Z"}
        ]})))
        .expect(1)
        .mount(&server)
        .await;

    let listed = client(&server.uri())
        .list_tags(ResourceKind::Task, task)
        .await
        .unwrap();

    assert_eq!(listed.tags[0].key.as_str(), "team");
    assert_eq!(listed.tags[0].value, "payments");
}

#[tokio::test]
async fn the_operator_labels_requests_with_the_acting_user_and_an_agent_never_does() {
    let server = MockServer::start().await;
    let user = Uuid::new_v4();
    Mock::given(method("GET"))
        .and(path("/v1/tasks"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tasks": []})))
        .mount(&server)
        .await;
    let url = Url::parse(&server.uri()).unwrap();

    for token in ["operator-token", TOKEN] {
        ApiClient::builder(url.clone())
            .token(token)
            .acting_user(user)
            .build()
            .unwrap()
            .list_tasks(&Default::default())
            .await
            .unwrap();
    }

    let labels: Vec<Option<String>> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request: &Request| {
            request
                .headers
                .get(ACTOR_HEADER)
                .map(|value| value.to_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(labels, [Some(user.to_string()), None]);
}

#[test]
fn a_base_url_keeps_its_path_prefix() {
    let api = ApiClient::builder(Url::parse("https://example.com/magentos").unwrap())
        .build()
        .unwrap();

    assert_eq!(api.base_url().as_str(), "https://example.com/magentos/");
    assert_eq!(
        api.endpoint("v1/tasks").unwrap().as_str(),
        "https://example.com/magentos/v1/tasks"
    );
}

#[test]
fn a_base_url_that_is_not_http_or_a_token_that_cannot_be_sent_is_refused() {
    for url in ["ftp://example.com", "mailto:ops@example.com"] {
        assert!(
            matches!(
                ApiClient::builder(Url::parse(url).unwrap()).build(),
                Err(ClientError::InvalidBaseUrl)
            ),
            "{url}"
        );
    }

    let url = Url::parse("http://localhost:8080").unwrap();
    assert!(
        ApiClient::builder(url.clone())
            .token("tok\r\n")
            .build()
            .is_ok()
    );
    assert!(matches!(
        ApiClient::builder(url).token("to\u{7}k").build(),
        Err(ClientError::InvalidToken)
    ));
}
