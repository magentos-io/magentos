//! Each operation makes its one API call, under the attempt's key.

use magentos_client::ApiClient;
use magentos_contracts::{
    ConnectionId, GroupId, OrganizationId, ProjectId, ProjectOwner, RepositoryId, ResourceKind,
    SecretExposure, SecretName, SecretScope, TaskId,
};
use magentos_ops::{IssueLink, NewResource, Operation, SecretValue};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path, query_param},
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
        "id": task, "mrn": format!("mrn:io.magentos:task:{task}"),
        "repository_id": Uuid::new_v4(), "title": "t", "base_sha": "a".repeat(40),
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
                "description": "The form loses the password.", "priority": 5,
                "external_link": {"connection_id": connection, "external_id": "acme/app#42"},
            })),
            task_json.clone(),
        ),
        (
            "PATCH",
            format!("/v1/tasks/{task}"),
            Some(json!({"priority": -3})),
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
            description: Some("The form loses the password.".to_owned()),
            priority: Some(5),
            base_sha: "b".repeat(40),
            issue: Some(IssueLink {
                connection_id: ConnectionId(connection),
                external_id: "acme/app#42".to_owned(),
                url: None,
            }),
        },
        Operation::EditTask {
            task_id: TaskId(task),
            title: None,
            description: None,
            priority: Some(-3),
        },
    ] {
        let result = operation.run(&api, "key-1").await;
        assert!(result.is_ok(), "{operation}: {result:?}");
    }
}

#[tokio::test]
async fn catalog_operations_call_their_routes() {
    let server = MockServer::start().await;
    let (organization, group, project, repository) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let report = json!({"blockers": [], "detached": []});
    let group_json = json!({
        "id": group, "mrn": format!("mrn:io.magentos:group:{group}"),
        "organization_id": organization, "parent_group_id": null, "name": "web",
        "created_at": "2026-11-10T10:00:00Z",
    });
    let repository_json = json!({
        "id": repository, "mrn": format!("mrn:io.magentos:repository:{repository}"),
        "project_id": project, "name": "web", "git_remote_url": "https://example.com/web.git",
        "default_ref": "refs/heads/trunk", "connection_id": null,
        "created_at": "2026-11-10T10:00:00Z",
    });
    for (verb, route, body, answer) in [
        (
            "POST",
            "/v1/groups".to_owned(),
            json!({"organization_id": organization, "parent_group_id": null, "name": "web"}),
            group_json.clone(),
        ),
        (
            "PATCH",
            format!("/v1/organizations/{organization}"),
            json!({"name": "acme"}),
            json!({"id": organization, "name": "acme"}),
        ),
        (
            "POST",
            format!("/v1/groups/{group}/move"),
            json!({"parent_group_id": null}),
            group_json,
        ),
        (
            "POST",
            format!("/v1/projects/{project}/move"),
            json!({"owner": {"owner_type": "organization", "owner_id": organization}, "force": true}),
            report.clone(),
        ),
        (
            "POST",
            format!("/v1/repositories/{repository}/move"),
            json!({"project_id": project, "force": false}),
            report,
        ),
        (
            "PATCH",
            format!("/v1/repositories/{repository}"),
            json!({"default_ref": "trunk"}),
            repository_json,
        ),
    ] {
        Mock::given(method(verb))
            .and(path(route))
            .and(header("idempotency-key", "key-1"))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("DELETE"))
        .and(path(format!("/v1/projects/{project}")))
        .and(query_param("force", "true"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"resource": "project", "id": project, "forced": true})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let api = api(&server).await;

    for operation in [
        Operation::Create(NewResource::Group {
            organization_id: OrganizationId(organization),
            parent_group_id: None,
            name: "web".to_owned(),
        }),
        Operation::Rename {
            resource: ResourceKind::Organization,
            id: organization,
            name: "acme".to_owned(),
        },
        Operation::MoveGroup {
            group_id: GroupId(group),
            parent_group_id: None,
        },
        Operation::MoveProject {
            project_id: ProjectId(project),
            owner: ProjectOwner::Organization(OrganizationId(organization)),
            force: true,
        },
        Operation::MoveRepository {
            repository_id: RepositoryId(repository),
            project_id: ProjectId(project),
            force: false,
        },
        Operation::EditRepository {
            repository_id: RepositoryId(repository),
            git_remote_url: None,
            default_ref: Some("trunk".to_owned()),
            required_approvals: None,
            merge_method: None,
        },
        Operation::Delete {
            resource: ResourceKind::Project,
            id: project,
            name: "app".to_owned(),
            force: true,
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

#[tokio::test]
async fn secret_operations_call_their_routes_and_never_show_the_value() {
    let server = MockServer::start().await;
    let project = Uuid::new_v4();
    let scope = SecretScope::Project(ProjectId(project));
    let name = SecretName::new("TEST_DATABASE_URL").unwrap();
    let secret = json!({
        "name": "TEST_DATABASE_URL", "scope": {"kind": "project", "id": project},
        "exposure": "checks", "version": 1,
        "created_at": "2026-11-22T10:00:00Z", "updated_at": "2026-11-22T10:00:00Z",
    });
    Mock::given(method("PUT"))
        .and(path(format!(
            "/v1/projects/{project}/secrets/TEST_DATABASE_URL"
        )))
        .and(header("idempotency-key", "key-1"))
        .and(body_json(
            json!({"value": "postgres://hidden", "exposure": "checks"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(secret))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/v1/projects/{project}/secrets/TEST_DATABASE_URL"
        )))
        .and(header("idempotency-key", "key-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "TEST_DATABASE_URL", "scope": {"kind": "project", "id": project},
        })))
        .expect(1)
        .mount(&server)
        .await;
    let api = api(&server).await;
    let set = Operation::SetSecret {
        environment: None,
        scope,
        name: name.clone(),
        value: SecretValue::new("postgres://hidden"),
        exposure: SecretExposure::Checks,
    };
    let delete = Operation::DeleteSecret {
        scope,
        environment: None,
        name,
    };

    for operation in [&set, &delete] {
        let result = operation.run(&api, "key-1").await;
        assert!(result.is_ok(), "{operation}: {result:?}");
    }
    for shown in [format!("{set}"), format!("{set:?}")] {
        assert!(!shown.contains("hidden"), "{shown}");
    }
    assert_eq!(set.command(), None);
    assert_eq!(
        delete.command().as_deref(),
        Some(format!("magentos secrets delete TEST_DATABASE_URL --project {project}").as_str())
    );
}

#[tokio::test]
async fn flow_and_document_operations_call_their_routes_with_the_key() {
    use magentos_contracts::StartFlowRequest;

    let server = MockServer::start().await;
    let task = Uuid::new_v4();
    let proposal = Uuid::new_v4();
    let run = json!({
        "id": Uuid::new_v4(), "root_task_id": task, "flow": "ship", "flow_scope": null,
        "flow_revision": 1, "step": 0, "step_id": "build", "attempt": 1,
        "status": "running", "current_task_id": null,
        "created_at": "2026-12-19T00:00:00Z", "updated_at": "2026-12-19T00:00:00Z",
    });
    for (route, body, answer) in [
        (
            format!("/v1/tasks/{task}/flow"),
            Some(json!({"flow": "ship"})),
            run.clone(),
        ),
        (format!("/v1/tasks/{task}/flow/approve"), None, run),
    ] {
        let mut mock = Mock::given(method("POST"))
            .and(path(route))
            .and(header("Idempotency-Key", "key-2"));
        if let Some(body) = body {
            mock = mock.and(body_json(body));
        }
        mock.respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path(format!("/v1/documents/proposals/{proposal}/answer")))
        .and(header("Idempotency-Key", "key-2"))
        .and(body_json(json!({"accept": false})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let api = api(&server).await;

    let start = Operation::StartFlow {
        task_id: TaskId(task),
        request: StartFlowRequest {
            flow: "ship".to_owned(),
        },
    };
    start.run(&api, "key-2").await.unwrap();
    Operation::ApproveFlowStep {
        task_id: TaskId(task),
    }
    .run(&api, "key-2")
    .await
    .unwrap();
    // The body of an answer is not a proposal the client can read back: only
    // the route, the key, and the refusal flag matter here.
    let _ = Operation::AnswerDocumentProposal {
        proposal_id: proposal,
        accept: false,
    }
    .run(&api, "key-2")
    .await;
    assert_eq!(start.spec().id, "io.magentos.flow.start");
    assert!(
        magentos_ops::CATALOG
            .iter()
            .any(|spec| spec.id == "io.magentos.document.save")
    );
}
