//! Each operation makes its one API call, under the attempt's key.

use magentos_client::ApiClient;
use magentos_contracts::{ConnectionId, RepositoryId, ResourceKind, TaskId};
use magentos_ops::{IssueLink, Operation};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};

async fn api(server: &MockServer) -> ApiClient {
    ApiClient::builder(Url::parse(&server.uri()).unwrap())
        .token("operator-token")
        .build()
        .unwrap()
}

#[tokio::test]
async fn each_operation_calls_its_route_with_the_key() {
    let server = MockServer::start().await;
    let task = Uuid::new_v4();
    let task_json = json!({
        "id": task, "repository_id": Uuid::new_v4(), "title": "t", "base_sha": "a".repeat(40),
        "status": "ready", "version": 2, "created_at": "2026-11-10T10:00:00Z",
    });
    let deleted = json!({"resource": "task", "id": task, "forced": false});
    let tag = json!({"key": "team", "value": "payments", "created_at": "2026-11-10T10:00:00Z"});
    let repository = Uuid::new_v4();
    let connection = Uuid::new_v4();
    for (verb, route, body, answer) in [
        (
            "POST",
            format!("/v1/tasks/{task}/release"),
            Some(json!({"lease_epoch": 3})),
            task_json.clone(),
        ),
        ("DELETE", format!("/v1/tasks/{task}"), None, deleted),
        // A `/` in a tag key stays inside its path segment.
        (
            "PUT",
            format!("/v1/tags/task/{task}/team%2Fa"),
            Some(json!({"value": "payments"})),
            tag.clone(),
        ),
        ("DELETE", format!("/v1/tags/task/{task}/team"), None, tag),
        (
            "POST",
            "/v1/tasks".to_owned(),
            Some(json!({
                "repository_id": repository, "title": "Fix the login", "base_sha": "b".repeat(40),
                "external_link": {"connection_id": connection, "external_id": "acme/app#42"},
            })),
            task_json.clone(),
        ),
    ] {
        let mut mock = Mock::given(method(verb))
            .and(path(route))
            .and(header("idempotency-key", "key-1"));
        if let Some(body) = body {
            mock = mock.and(body_json(body));
        }
        mock.respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .expect(1)
            .mount(&server)
            .await;
    }
    let api = api(&server).await;

    for operation in [
        Operation::ReleaseTask {
            task_id: TaskId(task),
            lease_epoch: 3,
        },
        Operation::DeleteTask {
            task_id: TaskId(task),
        },
        Operation::SetTag {
            resource: ResourceKind::Task,
            id: task,
            key: "team/a".to_owned(),
            value: "payments".to_owned(),
        },
        Operation::RemoveTag {
            resource: ResourceKind::Task,
            id: task,
            key: "team".to_owned(),
        },
        Operation::CreateTask {
            repository_id: RepositoryId(repository),
            title: "Fix the login".to_owned(),
            base_sha: "b".repeat(40),
            issue: Some(IssueLink {
                connection_id: ConnectionId(connection),
                external_id: "acme/app#42".to_owned(),
                url: None,
            }),
        },
    ] {
        let result = operation.run(&api, "key-1").await;
        assert!(result.is_ok(), "{operation}: {result:?}");
    }
}

#[tokio::test]
async fn a_refusal_comes_back_with_the_key_to_retry_with() {
    let server = MockServer::start().await;
    let task = TaskId(Uuid::new_v4());
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{}/release", task.0)))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({
            "code": "STALE_LEASE",
            "message": "the lease epoch is stale",
            "retryable": false,
        })))
        .mount(&server)
        .await;

    let error = Operation::ReleaseTask {
        task_id: task,
        lease_epoch: 1,
    }
    .run(&api(&server).await, "key-1")
    .await
    .unwrap_err();

    assert_eq!(error.code, "STALE_LEASE");
    assert_eq!(error.idempotency_key.as_deref(), Some("key-1"));
}
