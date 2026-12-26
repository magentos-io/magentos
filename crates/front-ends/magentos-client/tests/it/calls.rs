//! The typed calls against a mock API: what they send and how they report
//! errors.

use std::time::Duration;

use magentos_client::{ApiClient, ClientError};
use magentos_contracts::{
    AgentId, ClaimTaskRequest, CreateAgentRequest, EnvironmentName, IssueAgentTokenRequest,
    NextTaskRequest, OrganizationId, ProjectId, RegisterRunnerHostRequest, RepositoryId,
    ResourceKind, RunnerHostId, SecretExposure, SecretName, SecretScope, SetSecretRequest, TaskId,
    UpdateProjectRequest, UpdateTaskRequest,
};
use magentos_contracts::{CreateRoleBindingRequest, PredefinedRole, RoleRef, UserId};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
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
        requested_lease_seconds: Some(300),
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
async fn a_claim_that_names_no_duration_sends_none_and_asks_for_the_project_cap() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{}/claim", task.0)))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "task_id": task.0,
            "status": "claimed",
            "lease_epoch": 1,
            "expires_at": "2026-11-11T12:15:00Z",
            "max_lease_seconds": 900,
            "renew_before": "2026-11-11T12:10:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let lease = client(&server.uri())
        .claim_task(
            task,
            &ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim-cap",
        )
        .await
        .unwrap();

    assert_eq!(lease.max_lease_seconds, 900);
    assert_eq!(
        lease.renew_before.unwrap().to_rfc3339(),
        "2026-11-11T12:10:00+00:00"
    );
}

#[tokio::test]
async fn next_task_sends_its_key_and_reads_a_claim_or_an_empty_queue() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/tasks/next"))
        .and(header("idempotency-key", "next-1"))
        .and(body_json(json!({
            "requested_lease_seconds": 120,
            "repository_id": "00000000-0000-0000-0000-000000000000",
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"claimed": null})))
        .expect(1)
        .mount(&server)
        .await;

    let next = client(&server.uri())
        .next_task(
            &NextTaskRequest {
                requested_lease_seconds: Some(120),
                repository_id: Some(RepositoryId(uuid::Uuid::nil())),
                proxied_repositories_only: false,
            },
            "next-1",
        )
        .await
        .unwrap();

    assert!(next.claimed.is_none());
}

#[tokio::test]
async fn a_lease_stored_before_the_cap_existed_still_reads_with_the_default() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{}/claim", task.0)))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "task_id": task.0,
            "status": "claimed",
            "lease_epoch": 1,
            "expires_at": "2026-11-11T12:05:00Z",
        })))
        .mount(&server)
        .await;

    let lease = client(&server.uri())
        .claim_task(task, &claim(), "replayed")
        .await
        .unwrap();

    assert_eq!(lease.max_lease_seconds, 300);
    assert_eq!(lease.renew_before, None);
}

#[tokio::test]
async fn updating_a_project_patches_its_lease_cap_under_a_key() {
    let server = MockServer::start().await;
    let project = ProjectId(Uuid::new_v4());
    Mock::given(method("PATCH"))
        .and(path(format!("/v1/projects/{}", project.0)))
        .and(header("idempotency-key", "cap-1"))
        .and(body_json(json!({"max_lease_seconds": 900})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": project.0,
            "mrn": format!("mrn:io.magentos:project:{}", project.0),
            "name": "demo",
            "owner": null,
            "max_lease_seconds": 900,
            "created_at": "2026-11-11T12:00:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let updated = client(&server.uri())
        .update_project(
            project,
            &UpdateProjectRequest {
                name: None,
                max_lease_seconds: Some(900),
            },
            "cap-1",
        )
        .await
        .unwrap();

    assert_eq!(updated.max_lease_seconds, 900);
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
async fn setting_a_secret_puts_its_value_under_a_key_and_reads_no_value_back() {
    let server = MockServer::start().await;
    let organization = Uuid::new_v4();
    Mock::given(method("PUT"))
        .and(path(format!(
            "/v1/organizations/{organization}/secrets/TEST_DATABASE_URL"
        )))
        .and(header("idempotency-key", "secret-1"))
        .and(body_json(
            json!({"value": "postgres://x", "exposure": "harness"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "TEST_DATABASE_URL",
            "scope": {"kind": "organization", "id": organization},
            "exposure": "harness",
            "version": 1,
            "created_at": "2026-11-22T12:00:00Z",
            "updated_at": "2026-11-22T12:00:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let secret = client(&server.uri())
        .set_secret(
            SecretScope::Organization(OrganizationId(organization)),
            None,
            &SecretName::new("TEST_DATABASE_URL").unwrap(),
            &SetSecretRequest {
                value: "postgres://x".to_owned(),
                exposure: SecretExposure::Harness,
            },
            "secret-1",
        )
        .await
        .unwrap();

    assert_eq!(secret.version, 1);
    assert_eq!(secret.exposure, SecretExposure::Harness);
}

#[tokio::test]
async fn a_repository_secret_names_its_environment_in_the_query() {
    let server = MockServer::start().await;
    let repository = Uuid::new_v4();
    Mock::given(method("DELETE"))
        .and(path(format!("/v1/repositories/{repository}/secrets/KEY")))
        .and(query_param("environment", "test"))
        .and(header("idempotency-key", "delete-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "KEY",
            "scope": {"kind": "repository", "id": repository},
            "environment": "test",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let deleted = client(&server.uri())
        .delete_secret(
            SecretScope::Repository(RepositoryId(repository)),
            Some(&EnvironmentName::new("test").unwrap()),
            &SecretName::new("KEY").unwrap(),
            "delete-1",
        )
        .await
        .unwrap();

    assert_eq!(deleted.environment.unwrap().as_str(), "test");
}

#[tokio::test]
async fn task_secrets_name_the_lease_epoch() {
    let server = MockServer::start().await;
    let task = Uuid::new_v4();
    let project = Uuid::new_v4();
    Mock::given(method("GET"))
        .and(path(format!("/v1/tasks/{task}/secrets")))
        .and(query_param("lease_epoch", "3"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"secrets": [{
                "name": "KEY",
                "value": "v",
                "exposure": "checks",
                "scope": {"kind": "project", "id": project},
            }]})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let secrets = client(&server.uri())
        .task_secrets(TaskId(task), 3)
        .await
        .unwrap();

    assert_eq!(secrets.secrets[0].name.as_str(), "KEY");
    assert_eq!(secrets.secrets[0].value, "v");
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

#[tokio::test]
async fn a_derived_client_sends_its_own_token_and_leaves_the_original_alone() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    for (token, status) in [(TOKEN, 404), ("mag_other_9876543210", 409)] {
        Mock::given(method("GET"))
            .and(path(format!("/v1/tasks/{}", task.0)))
            .and(header("authorization", format!("Bearer {token}").as_str()))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                "code": "SEEN", "message": token, "retryable": false,
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let original = client(&server.uri());
    // Surrounding whitespace, as a pasted token carries, is trimmed.
    let derived = original.with_token(" mag_other_9876543210\n").unwrap();

    let own = original.get_task(task).await.unwrap_err();
    let other = derived.get_task(task).await.unwrap_err();

    assert_eq!((own.http_status, own.message.as_str()), (Some(404), TOKEN));
    assert_eq!(other.http_status, Some(409));
    assert_eq!(other.message, "mag_other_9876543210");
    assert!(
        original.with_token("bad\ntoken").is_err(),
        "a token a header cannot carry is refused"
    );
}

#[tokio::test]
async fn editing_a_task_patches_only_what_changes_under_a_key() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("PATCH"))
        .and(path(format!("/v1/tasks/{}", task.0)))
        .and(header("idempotency-key", "edit-1"))
        .and(body_json(json!({"priority": -3})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": task.0, "mrn": format!("mrn:io.magentos:task:{}", task.0),
            "repository_id": Uuid::new_v4(), "title": "t", "description": "Body",
            "priority": -3, "base_sha": "a".repeat(40), "status": "ready", "version": 2,
            "created_at": "2026-11-16T10:00:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let request = UpdateTaskRequest {
        priority: Some(-3),
        ..UpdateTaskRequest::default()
    };
    let updated = client(&server.uri())
        .update_task(task, &request, "edit-1")
        .await
        .unwrap();

    assert_eq!(
        (updated.priority, updated.description.as_str()),
        (-3, "Body")
    );
}

#[tokio::test]
async fn enrolling_creates_an_agent_and_issues_a_token_under_their_keys() {
    let server = MockServer::start().await;
    let project = ProjectId(Uuid::new_v4());
    let agent = AgentId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/projects/{}/agents", project.0)))
        .and(header("idempotency-key", "create-1"))
        .and(body_json(
            json!({"name": "claude-1", "harness": "claude-code"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": agent.0, "mrn": format!("mrn:io.magentos:agent:{}", agent.0),
            "project_id": project.0, "name": "claude-1", "harness": "claude-code",
            "model": null, "created_at": "2026-11-16T10:00:00Z", "disabled_at": null,
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/identity/v1/agents/{}/tokens", agent.0)))
        .and(header("idempotency-key", "token-1"))
        .and(body_json(json!({"expires_in_seconds": 28_800})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": Uuid::new_v4(), "mrn": "mrn:io.magentos:agent_token:x", "agent_id": agent.0,
            "prefix": "abcd", "created_at": "2026-11-16T10:00:00Z",
            "expires_at": "2026-11-16T18:00:00Z", "revoked_at": null, "token": "mag_abcd_secret",
        })))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server.uri());

    let created = api
        .create_agent(
            project,
            &CreateAgentRequest {
                duty: None,
                name: "claude-1".to_owned(),
                harness: Some("claude-code".to_owned()),
                model: None,
            },
            "create-1",
        )
        .await
        .unwrap();
    let token = api
        .issue_agent_token(
            created.id,
            &IssueAgentTokenRequest {
                expires_in_seconds: Some(28_800),
            },
            "token-1",
        )
        .await
        .unwrap();

    assert_eq!(created.id, agent);
    assert_eq!(token.token.as_deref(), Some("mag_abcd_secret"));
}

#[tokio::test]
async fn an_analytics_query_goes_through_the_api_and_reads_its_table() {
    let server = MockServer::start().await;
    let query: magentos_contracts::MetricQuery = serde_json::from_value(json!({
        "metrics": ["attempt.success_rate"],
        "group_by": ["repository"],
        "time": {"from": "2026-11-01T00:00:00Z", "to": "2026-11-08T00:00:00Z", "grain": "day"},
    }))
    .unwrap();
    Mock::given(method("POST"))
        .and(path("/analytics/v1/query"))
        .and(header("authorization", format!("Bearer {TOKEN}")))
        .and(body_json(&query))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "columns": [
                {"name": "time", "kind": "time"},
                {"name": "repository", "kind": "dimension"},
                {"name": "attempt.success_rate", "kind": "metric", "unit": "ratio"},
            ],
            "rows": [["2026-11-01T00:00:00Z", "api", 0.5]],
            "truncated": false,
            "freshness": {"as_of": "2026-11-08T00:00:00Z", "lag_seconds": 0.2},
        })))
        .mount(&server)
        .await;

    let result = client(&server.uri()).analytics_query(&query).await.unwrap();

    assert_eq!(
        result.rows,
        [[json!("2026-11-01T00:00:00Z"), json!("api"), json!(0.5)]]
    );
    assert_eq!(result.freshness.lag_seconds, Some(0.2));
}

#[tokio::test]
async fn a_deployment_without_analytics_says_so() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/analytics/v1/metrics"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "code": "ANALYTICS_DISABLED",
            "message": "this deployment runs no analytics service",
            "retryable": false,
        })))
        .mount(&server)
        .await;

    let error = client(&server.uri()).analytics_metrics().await.unwrap_err();

    assert_eq!(error.code, "ANALYTICS_DISABLED");
    assert!(!error.retryable);
}

#[tokio::test]
async fn a_host_registration_is_a_keyed_put() {
    let server = MockServer::start().await;
    let host = RunnerHostId(Uuid::new_v4());
    let response = json!({
        "id": host.0,
        "owner": {"owner_type": "project", "owner_id": Uuid::nil()},
        "name": "build-1",
        "hardware": {},
        "capacity": {"cpu": "8"},
        "software": {},
        "agents": [],
        "registered_at": "2026-12-01T00:00:00Z",
        "reported_at": "2026-12-01T00:00:00Z",
    });
    Mock::given(method("PUT"))
        .and(path(format!("/v1/runner-hosts/{}", host.0)))
        .and(header("idempotency-key", "host-1"))
        .and(body_json(json!({
            "name": "build-1",
            "hardware": {},
            "capacity": {"cpu": "8"},
            "software": {},
            "offer": {},
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(response))
        .expect(1)
        .mount(&server)
        .await;

    let request = RegisterRunnerHostRequest {
        name: "build-1".to_owned(),
        capacity: [("cpu".to_owned(), "8".to_owned())].into(),
        ..RegisterRunnerHostRequest::default()
    };
    let registered = client(&server.uri())
        .register_runner_host(host, &request, "host-1")
        .await
        .unwrap();
    assert_eq!(registered.id, host);
    assert_eq!(registered.capacity["cpu"], "8");
}

#[tokio::test]
async fn a_placement_policy_is_read_and_set() {
    let server = MockServer::start().await;
    let project = ProjectId(Uuid::new_v4());
    let route = format!("/v1/projects/{}/placement-policy", project.0);
    let response = |version: i32, strategy: &str| {
        json!({
            "project_id": project,
            "version": version,
            "policy": {"strategy": strategy, "reservation_window_seconds": 300,
                       "switch_margin": 0.1, "exploration": 0.05, "rules": []},
            "defined_by": null,
            "defined_at": null,
        })
    };
    Mock::given(method("GET"))
        .and(path(route.clone()))
        .respond_with(ResponseTemplate::new(200).set_body_json(response(0, "balanced")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(route))
        .and(header("idempotency-key", "policy-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(response(1, "pack")))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server.uri());
    assert_eq!(client.placement_policy(project).await.unwrap().version, 0);
    let policy = magentos_contracts::PlacementPolicy {
        strategy: magentos_contracts::PlacementStrategy::Pack,
        ..Default::default()
    };
    let set = client
        .set_placement_policy(project, &policy, "policy-1")
        .await
        .unwrap();
    assert_eq!(set.version, 1);
    assert_eq!(set.policy, policy);
}

#[tokio::test]
async fn opening_an_issue_posts_it_under_a_key() {
    let server = MockServer::start().await;
    let connection = magentos_contracts::ConnectionId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/connections/{}/issues", connection.0)))
        .and(header("idempotency-key", "issue-1"))
        .and(body_json(json!({
            "target": "acme/app", "title": "Faster login", "description": "4 s now",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "external_id": "acme/app#12", "title": "Faster login", "description": "4 s now",
            "state": "open", "url": "https://github.com/acme/app/issues/12",
            "labels": [], "assignees": [], "updated_at": null, "version": null,
        })))
        .expect(1)
        .mount(&server)
        .await;

    let issue = client(&server.uri())
        .create_issue(
            connection,
            &magentos_contracts::CreateTrackerIssueRequest {
                target: "acme/app".to_owned(),
                title: "Faster login".to_owned(),
                description: "4 s now".to_owned(),
            },
            "issue-1",
        )
        .await
        .unwrap();

    assert_eq!(issue.external_id, "acme/app#12");
}

#[tokio::test]
async fn giving_a_role_posts_the_binding_under_a_key() {
    let server = MockServer::start().await;
    let (binding, user, project) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path("/v1/role-bindings"))
        .and(header("idempotency-key", "give-1"))
        .and(body_json(json!({
            "role": "member",
            "user_id": user,
            "group_id": null,
            "organization_id": null,
            "project_id": project,
            "agent_id": null,
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": binding,
            "role": "member",
            "role_name": "member",
            "user_id": user,
            "group_id": null,
            "organization_id": null,
            "project_id": project,
            "agent_id": null,
            "created_by": null,
            "created_at": "2026-12-15T12:00:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let given = client(&server.uri())
        .create_role_binding(
            &CreateRoleBindingRequest {
                role: RoleRef::Predefined(PredefinedRole::Member),
                user_id: Some(UserId(user)),
                group_id: None,
                organization_id: None,
                project_id: Some(ProjectId(project)),
                agent_id: None,
            },
            "give-1",
        )
        .await
        .unwrap();

    assert_eq!(given.id.0, binding);
    assert_eq!(given.role, RoleRef::Predefined(PredefinedRole::Member));
}

#[tokio::test]
async fn instruction_calls_send_their_keys_and_read_an_empty_answer() {
    use magentos_contracts::{InstructionAssignment, Scope};

    let server = MockServer::start().await;
    let instruction = Uuid::new_v4();
    let organization = Uuid::nil();
    Mock::given(method("POST"))
        .and(path(format!("/v1/instructions/{instruction}/assignments")))
        .and(header("Idempotency-Key", "assign-1"))
        .and(body_json(json!({
            "scope": "organization", "scope_id": organization, "locked": true
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "scope": "organization", "scope_id": organization, "locked": true
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v1/instructions/{instruction}")))
        .and(header("Idempotency-Key", "delete-1"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/instructions/effective"))
        .and(query_param("scope", "project"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "entries": [], "rendered_bytes": 0, "limit_bytes": 32768
        })))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server.uri());

    let assigned = api
        .assign_instruction(
            instruction,
            &InstructionAssignment {
                scope: Scope::Organization,
                scope_id: organization,
                locked: true,
            },
            "assign-1",
        )
        .await
        .unwrap();
    assert!(assigned.locked);
    api.delete_instruction(instruction, "delete-1")
        .await
        .unwrap();
    let view = api
        .scope_instructions(Scope::Project, Uuid::new_v4())
        .await
        .unwrap();
    assert_eq!(view.limit_bytes, 32768);
}

fn document_body(kind: &str, name: &str, scope: serde_json::Value) -> serde_json::Value {
    json!({
        "key": {"kind": kind, "scope": scope, "name": name},
        "revision": 3,
        "status": "approved",
        "enforced": false,
        "content_hash": "abc",
        "document": {},
        "updated_by": null,
        "updated_at": null,
    })
}

#[tokio::test]
async fn a_document_is_read_by_kind_name_and_scope() {
    use magentos_contracts::{DocumentKey, DocumentKind, ScopeRef};
    let server = MockServer::start().await;
    let project = Uuid::new_v4();
    Mock::given(method("GET"))
        .and(path("/v1/documents/limits/default"))
        .and(query_param("scope", "project"))
        .and(query_param("id", project.to_string().as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(document_body(
            "limits",
            "default",
            json!({"scope": "project", "id": project}),
        )))
        .expect(1)
        .mount(&server)
        .await;

    let head = client(&server.uri())
        .get_document(&DocumentKey {
            kind: DocumentKind::Limits,
            scope: ScopeRef::project(project),
            name: "default".to_owned(),
        })
        .await
        .unwrap();

    assert_eq!(head.revision, 3);
}

#[tokio::test]
async fn saving_a_document_puts_it_under_its_key() {
    use magentos_contracts::{DocumentKind, SaveDocumentRequest, ScopeRef};
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/v1/documents/flow/ship"))
        .and(header("Idempotency-Key", "save-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(document_body(
            "flow",
            "ship",
            json!({"scope": "tenant", "id": null}),
        )))
        .expect(1)
        .mount(&server)
        .await;

    client(&server.uri())
        .save_document(
            DocumentKind::Flow,
            "ship",
            &SaveDocumentRequest {
                scope: ScopeRef::TENANT,
                document: json!({"steps": []}),
                expected_revision: Some(2),
                enforced: None,
                reason: None,
            },
            "save-1",
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn approving_a_flow_step_posts_to_the_task_with_a_key() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{}/flow/approve", task.0)))
        .and(header("Idempotency-Key", "approve-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": Uuid::new_v4(),
            "root_task_id": task,
            "flow": "ship",
            "flow_scope": null,
            "flow_revision": 1,
            "step": 1,
            "step_id": "review",
            "attempt": 1,
            "status": "running",
            "current_task_id": null,
            "created_at": "2026-12-19T00:00:00Z",
            "updated_at": "2026-12-19T00:00:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let run = client(&server.uri())
        .approve_flow_step(task, "approve-1")
        .await
        .unwrap();

    assert_eq!(run.step_id, "review");
}
