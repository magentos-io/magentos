//! HTTP-level tests for proposing and reading changes.
//!
//! The Git host is a mock server, so these tests prove what Magentos asks of
//! the host and in which order, not how GitHub itself behaves.

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

use super::{
    TEST_OPERATOR_TOKEN, TEST_ROOT_KEY, agent_token, get, get_as, post, post_as, project_body, put,
    seed_owner, seed_tracker_connection, send, tracker_app,
};
use axum::http::Method;

const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RESULT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BRANCH: &str = "magentos/task-1";
const MERGE_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";

/// A task leased by `agent` at epoch 1 whose repository lives on a mock GitHub.
struct Proposal {
    pool: PgPool,
    app: Router,
    server: MockServer,
    task_id: String,
    project_id: String,
    token: String,
}

impl Proposal {
    /// Builds the repository with a connection of the given provider, or without one.
    async fn new(pool: PgPool, connection: Option<&str>) -> Self {
        seed_owner(&pool).await;
        let app = tracker_app(pool.clone());
        let server = MockServer::start().await;
        let (_, project) = post(&app, "/v1/projects", Some("project"), project_body("alpha")).await;
        let connection_id = match connection {
            Some(provider) => Some(
                seed_tracker_connection(&app, provider, json!({"base_url": server.uri()})).await,
            ),
            None => None,
        };
        let (status, repository) = post(
            &app,
            "/v1/repositories",
            Some("repository"),
            json!({
                "project_id": project["id"],
                "name": "app",
                "git_remote_url": "https://github.com/acme/app.git",
                "default_ref": null,
                "connection_id": connection_id,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{repository}");
        let (_, task) = post(
            &app,
            "/v1/tasks",
            Some("task"),
            json!({"repository_id": repository["id"], "title": "t", "base_sha": BASE_SHA}),
        )
        .await;
        let task_id = task["id"].as_str().unwrap().to_owned();
        let project_id = project["id"].as_str().unwrap().to_owned();
        let (_, token) = agent_token(&app, &project_id, "holder").await;
        let (status, lease) = post_as(
            &app,
            &token,
            &format!("/v1/tasks/{task_id}/claim"),
            "claim",
            json!({"requested_lease_seconds": 60}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{lease}");
        Self {
            pool,
            app,
            server,
            task_id,
            project_id,
            token,
        }
    }

    async fn github(pool: PgPool) -> Self {
        Self::new(pool, Some("github")).await
    }

    /// Makes the mock host report `BRANCH` at `head`, related to the base by `relation`.
    async fn host_reports(&self, head: &str, relation: &str) {
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/git/ref/heads/{BRANCH}")))
            .and(header("authorization", "Bearer ghp_test_token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ref": format!("refs/heads/{BRANCH}"),
                "object": {"sha": head, "type": "commit"},
            })))
            .mount(&self.server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/compare/{BASE_SHA}...{head}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"status": relation, "ahead_by": 1, "behind_by": 0})),
            )
            .mount(&self.server)
            .await;
    }

    fn body(&self, epoch: i64) -> Value {
        json!({
            "lease_epoch": epoch,
            "result_sha": RESULT_SHA,
            "branch": BRANCH,
        })
    }

    async fn propose(&self, key: &str, body: Value) -> (StatusCode, Value) {
        self.propose_as(&self.token, key, body).await
    }

    async fn propose_as(&self, token: &str, key: &str, body: Value) -> (StatusCode, Value) {
        post_as(
            &self.app,
            token,
            &format!("/v1/tasks/{}/changes", self.task_id),
            key,
            body,
        )
        .await
    }

    async fn host_calls(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    async fn task_status(&self) -> String {
        sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1::uuid")
            .bind(&self.task_id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn change_count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM changes")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_proposal_is_verified_with_the_host_then_recorded(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;

    let (status, change) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::CREATED, "{change}");
    assert_eq!(change["task_id"], fixture.task_id.as_str());
    let (_, task) = get(&fixture.app, &format!("/v1/tasks/{}", fixture.task_id)).await;
    assert_eq!(change["proposed_by"], task["lease"]["holder_id"]);
    assert_eq!(change["base_sha"], BASE_SHA);
    assert_eq!(change["result_sha"], RESULT_SHA);
    assert_eq!(change["branch"], BRANCH);
    assert_eq!(change["status"], "proposed");
    assert_eq!(change["lease_epoch"], 1);
    assert_eq!(fixture.task_status().await, "change_proposed");
    assert!(!change.to_string().contains("ghp_test_token"));

    let change_id = change["id"].as_str().unwrap();
    let (status, read) = get(&fixture.app, &format!("/v1/changes/{change_id}")).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read, change);
    let (status, read) = get_as(
        &fixture.app,
        &fixture.token,
        &format!("/v1/changes/{change_id}"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the agent reads its own project's change"
    );
    assert_eq!(read, change);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_lost_proposal_is_found_by_listing_the_tasks_changes(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    let (_, change) = fixture.propose("propose-1", fixture.body(1)).await;

    // The agent never saw that answer and retries under a new key.
    let (status, error) = fixture.propose("propose-2", fixture.body(1)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");

    let list = format!("/v1/changes?task_id={}", fixture.task_id);
    let (status, listed) = get_as(&fixture.app, &fixture.token, &list).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["changes"], json!([change]));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn listing_changes_needs_a_task_of_the_callers_project(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let (_, other) = post(
        &fixture.app,
        "/v1/projects",
        Some("other-project"),
        project_body("beta"),
    )
    .await;
    let (_, outsider) = agent_token(&fixture.app, other["id"].as_str().unwrap(), "outsider").await;

    let list = format!("/v1/changes?task_id={}", fixture.task_id);
    let (status, error) = get_as(&fixture.app, &outsider, &list).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "NOT_FOUND");

    let (status, listed) = get(&fixture.app, &list).await;
    assert_eq!(status, StatusCode::OK, "the operator sees every project");
    assert_eq!(listed["changes"], json!([]));

    // Without a task the listing spans every task; a malformed one is refused.
    let (status, _) = get(&fixture.app, "/v1/changes").await;
    assert_eq!(status, StatusCode::OK);
    for query in ["?task_id=not-a-uuid", "?task_id=&status=proposed"] {
        let (status, error) = get(&fixture.app, &format!("/v1/changes{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {error}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{query}");
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repeated_key_returns_the_stored_change_without_asking_the_host(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    let (_, first) = fixture.propose("propose-1", fixture.body(1)).await;
    assert!(fixture.host_calls().await > 0);
    // The agent kept working: the branch no longer points at the proposed
    // commit, and the host would now answer nothing at all.
    fixture.server.reset().await;

    let (status, second) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_eq!(second, first);
    assert_eq!(
        fixture.host_calls().await,
        0,
        "the host was not asked again"
    );
    assert_eq!(fixture.change_count().await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_key_reused_for_another_request_conflicts(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    fixture.propose("propose-1", fixture.body(1)).await;
    let other = json!({
        "lease_epoch": 1,
        "result_sha": "c".repeat(40),
        "branch": BRANCH,
    });

    let (status, error) = fixture.propose("propose-1", other).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_KEY_REUSED");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_branch_that_moved_is_a_conflict_and_records_nothing(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let elsewhere = "c".repeat(40);
    fixture.host_reports(&elsewhere, "ahead").await;

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "CONFLICT");
    assert!(
        error["message"].as_str().unwrap().contains(&elsewhere),
        "the answer says where the branch points: {error}"
    );
    assert_eq!(fixture.change_count().await, 0);
    assert_eq!(fixture.task_status().await, "claimed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_branch_that_does_not_build_on_the_base_is_a_conflict(pool: PgPool) {
    for relation in ["diverged", "behind", "identical"] {
        let fixture = Proposal::github(pool.clone()).await;
        fixture.host_reports(RESULT_SHA, relation).await;

        let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

        assert_eq!(status, StatusCode::CONFLICT, "{relation}: {error}");
        assert_eq!(error["code"], "CONFLICT", "{relation}");
        assert_eq!(fixture.change_count().await, 0, "{relation}");
        // The next iteration seeds the same names again.
        sqlx::query(
            "TRUNCATE tasks, repositories, projects, connections, encrypted_secrets, \
             organizations, idempotency_keys, leases, events, outbox CASCADE",
        )
        .execute(&pool)
        .await
        .unwrap();
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_branch_missing_at_the_host_is_not_found(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/acme/app/git/ref/heads/{BRANCH}")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&fixture.server)
        .await;

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "NOT_FOUND");
    assert_eq!(fixture.change_count().await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_caller_without_a_valid_lease_cannot_make_the_host_answer(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;

    let (stale_status, stale) = fixture.propose("stale", fixture.body(7)).await;
    // Another agent of the project, with the holder's epoch.
    let (_, stranger) = agent_token(&fixture.app, &fixture.project_id, "stranger").await;
    let (stranger_status, other) = fixture
        .propose_as(&stranger, "stranger", fixture.body(1))
        .await;

    assert_eq!(stale_status, StatusCode::CONFLICT);
    assert_eq!(stale["code"], "STALE_LEASE");
    assert_eq!(stranger_status, StatusCode::CONFLICT);
    assert_eq!(other["code"], "CONFLICT");
    assert_eq!(fixture.host_calls().await, 0, "no credential was used");
    assert_eq!(fixture.change_count().await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_expired_lease_cannot_make_the_host_answer(pool: PgPool) {
    let fixture = Proposal::github(pool.clone()).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    sqlx::query("UPDATE leases SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(fixture.host_calls().await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_second_proposal_for_the_task_is_refused_before_the_host_is_asked(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    fixture.propose("propose-1", fixture.body(1)).await;
    let calls = fixture.host_calls().await;

    let (status, error) = fixture.propose("propose-2", fixture.body(1)).await;

    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(fixture.host_calls().await, calls);
    assert_eq!(fixture.change_count().await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_without_a_connection_cannot_have_its_branch_verified(pool: PgPool) {
    let fixture = Proposal::new(pool, None).await;

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["code"], "UNSUPPORTED_OPERATION");
    assert_eq!(fixture.change_count().await, 0);
    assert_eq!(fixture.task_status().await, "claimed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_provider_without_git_host_support_cannot_have_its_branch_verified(pool: PgPool) {
    // GitLab accepts a token connection but has no Git host adapter yet.
    let fixture = Proposal::new(pool, Some("gitlab")).await;

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["code"], "UNSUPPORTED_OPERATION");
    assert_eq!(fixture.change_count().await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn another_agent_with_the_holders_epoch_cannot_act_or_reach_the_host(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    // Any call to the host fails the test when the server is dropped.
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&fixture.server)
        .await;
    // Agent B reads the holder's epoch, which the task exposes, and tries it.
    let (_, intruder) = agent_token(&fixture.app, &fixture.project_id, "intruder").await;
    let (_, task) = get_as(
        &fixture.app,
        &intruder,
        &format!("/v1/tasks/{}", fixture.task_id),
    )
    .await;
    let epoch = task["lease"]["epoch"].as_i64().unwrap();
    let path = |action: &str| format!("/v1/tasks/{}/{action}", fixture.task_id);

    let (renew, renew_error) = post_as(
        &fixture.app,
        &intruder,
        &path("renew"),
        "renew",
        json!({"lease_epoch": epoch, "requested_lease_seconds": 60}),
    )
    .await;
    let (release, release_error) = post_as(
        &fixture.app,
        &intruder,
        &path("release"),
        "release",
        json!({"lease_epoch": epoch}),
    )
    .await;
    let (propose, propose_error) = fixture
        .propose_as(&intruder, "propose", fixture.body(epoch))
        .await;

    for (status, error) in [
        (renew, renew_error),
        (release, release_error),
        (propose, propose_error),
    ] {
        assert_eq!(status, StatusCode::CONFLICT, "{error}");
        assert!(
            ["CONFLICT", "STALE_LEASE"].contains(&error["code"].as_str().unwrap()),
            "{error}"
        );
    }
    assert_eq!(fixture.host_calls().await, 0);
    assert_eq!(fixture.change_count().await, 0);
    assert_eq!(
        fixture.task_status().await,
        "claimed",
        "the holder keeps the task"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn changes_are_listed_across_tasks_by_state_and_repository(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    let (_, change) = fixture.propose("propose-1", fixture.body(1)).await;
    let (_, task) = get(&fixture.app, &format!("/v1/tasks/{}", fixture.task_id)).await;
    let repository_id = task["repository_id"].as_str().unwrap();

    for query in [
        "status=proposed".to_owned(),
        format!("repository_id={repository_id}&status=proposed&limit=5"),
    ] {
        let (status, listed) = get(&fixture.app, &format!("/v1/changes?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}: {listed}");
        assert_eq!(listed["changes"], json!([change]), "{query}");
    }
    let (_, listed) = get(&fixture.app, "/v1/changes?status=integrated").await;
    assert_eq!(listed["changes"], json!([]));
    let project_id = task["project_id"].as_str().unwrap();
    let (_, listed) = get(
        &fixture.app,
        &format!("/v1/changes?project_id={project_id}"),
    )
    .await;
    assert_eq!(listed["changes"], json!([change]));
    let (_, listed) = get(
        &fixture.app,
        &format!("/v1/changes?project_id={}", uuid::Uuid::new_v4()),
    )
    .await;
    assert_eq!(listed["changes"], json!([]));
    let (_, listed) = get(
        &fixture.app,
        &format!("/v1/changes?repository_id={}", uuid::Uuid::new_v4()),
    )
    .await;
    assert_eq!(listed["changes"], json!([]));

    // An agent of another project sees none of them.
    let (_, other) = post(
        &fixture.app,
        "/v1/projects",
        Some("other-project"),
        project_body("beta"),
    )
    .await;
    let (_, outsider) = agent_token(&fixture.app, other["id"].as_str().unwrap(), "outsider").await;
    let (status, listed) = get_as(&fixture.app, &outsider, "/v1/changes").await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["changes"], json!([]));
    let (_, listed) = get_as(&fixture.app, &fixture.token, "/v1/changes").await;
    assert_eq!(listed["changes"], json!([change]));

    for query in ["status=bogus", "limit=0", "task=1"] {
        let (status, error) = get(&fixture.app, &format!("/v1/changes?{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {error}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{query}");
    }
}

/// A pull request for `BRANCH` at the result, as the mock host reports it.
fn pull_request(number: u64, state: &str) -> Value {
    json!({
        "number": number,
        "state": state,
        "html_url": format!("https://github.com/acme/app/pull/{number}"),
        "head": {"sha": RESULT_SHA, "ref": BRANCH},
        "base": {"ref": "main"},
        "mergeable": true,
    })
}

impl Proposal {
    /// Proposes the result, verified by the host, and returns the change id.
    async fn proposed(&self) -> String {
        self.host_reports(RESULT_SHA, "ahead").await;
        let (status, change) = self.propose("propose-1", self.body(1)).await;
        assert_eq!(status, StatusCode::CREATED, "{change}");
        change["id"].as_str().unwrap().to_owned()
    }

    /// Makes the host report one check on the result with `conclusion`.
    async fn checks_conclude(&self, conclusion: &str) {
        Mock::given(method("GET"))
            .and(path(format!(
                "/repos/acme/app/commits/{RESULT_SHA}/check-runs"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total_count": 1,
                "check_runs": [{
                    "name": "test",
                    "head_sha": RESULT_SHA,
                    "status": "completed",
                    "conclusion": conclusion,
                    "app": {"slug": "github-actions"},
                    "completed_at": "2026-11-11T10:00:00Z",
                }],
            })))
            .mount(&self.server)
            .await;
    }

    /// Makes the host hold no pull request for the branch, and open #7 when asked.
    async fn host_opens_pull_requests(&self) {
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/pulls"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&self.server)
            .await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/app/pulls"))
            .respond_with(ResponseTemplate::new(201).set_body_json(pull_request(7, "open")))
            .expect(1)
            .mount(&self.server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/pulls/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(pull_request(7, "open")))
            .mount(&self.server)
            .await;
    }

    /// The outbox worker with the integration handlers, on this database.
    fn worker(&self) -> magentos_worker::Worker {
        let cipher =
            magentos_storage::SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
        let store = magentos_storage::Store::with_secret_cipher(self.pool.clone(), cipher);
        let hosts =
            magentos_providers::GitHostRegistry::with_builtin(magentos_domain::BaseUrlPolicy {
                allow_private_hosts: true,
            });
        magentos_worker::integration_handlers(store.clone(), hosts)
            .into_iter()
            .fold(
                magentos_worker::Worker::new(store, magentos_worker::WorkerSettings::default()),
                magentos_worker::Worker::with_handler,
            )
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_approved_change_is_merged_at_its_result_once_its_checks_pass(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let change_id = fixture.proposed().await;
    fixture.host_opens_pull_requests().await;
    fixture.checks_conclude("success").await;
    Mock::given(method("PUT"))
        .and(path("/repos/acme/app/pulls/7/merge"))
        .and(wiremock::matchers::body_json(
            json!({"sha": RESULT_SHA, "merge_method": "merge"}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"sha": MERGE_SHA, "merged": true})),
        )
        .expect(1)
        .mount(&fixture.server)
        .await;
    let worker = fixture.worker();

    let report = worker.drain().await.unwrap();
    assert_eq!(report.completed, 1, "{report:?}");
    let (_, integration) = get(
        &fixture.app,
        &format!("/v1/changes/{change_id}/integration"),
    )
    .await;
    assert_eq!(integration["status"], "validated", "{integration}");
    assert_eq!(integration["pull_request"]["number"], 7);
    assert_eq!(integration["checks"][0]["conclusion"], "success");
    assert_eq!(fixture.task_status().await, "change_proposed");

    let (status, approved) = post(
        &fixture.app,
        &format!("/v1/changes/{change_id}/approve"),
        Some("approve-1"),
        json!({"note": "read the diff"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let (status, refused) = post_as(
        &fixture.app,
        &fixture.token,
        &format!("/v1/changes/{change_id}/approve"),
        "approve-agent",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    worker.drain().await.unwrap();

    let (_, integration) = get(
        &fixture.app,
        &format!("/v1/changes/{change_id}/integration"),
    )
    .await;
    assert_eq!(integration["status"], "integrated", "{integration}");
    assert_eq!(integration["merge_sha"], MERGE_SHA);
    assert_eq!(integration["reviews"][0]["note"], "read the diff");
    assert_eq!(fixture.task_status().await, "completed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_failed_check_rejects_the_change_and_requeues_the_task(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let change_id = fixture.proposed().await;
    fixture.host_opens_pull_requests().await;
    fixture.checks_conclude("failure").await;

    fixture.worker().drain().await.unwrap();

    let (_, integration) = get(
        &fixture.app,
        &format!("/v1/changes/{change_id}/integration"),
    )
    .await;
    assert_eq!(integration["status"], "rejected", "{integration}");
    assert_eq!(integration["outcome"], "check test concluded failure");
    assert_eq!(fixture.task_status().await, "ready");
    let (status, late) = post(
        &fixture.app,
        &format!("/v1/changes/{change_id}/approve"),
        Some("approve-late"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_diff_is_what_the_host_compares_between_base_and_result(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let change_id = fixture.proposed().await;
    // Forget the comparison that verified the proposal.
    fixture.server.reset().await;
    Mock::given(method("GET"))
        .and(path(format!("/repos/acme/app/compare/{BASE_SHA}...{RESULT_SHA}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "ahead",
            "commits": [{"sha": RESULT_SHA, "commit": {"message": "Fix it", "author": {"name": "a"}}}],
            "files": [{"filename": "src/lib.rs", "status": "modified", "additions": 2,
                       "deletions": 1, "patch": "@@ -1 +1,2 @@"}],
        })))
        .mount(&fixture.server)
        .await;

    let (status, diff) = get_as(
        &fixture.app,
        &fixture.token,
        &format!("/v1/changes/{change_id}/diff"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{diff}");
    assert_eq!(diff["commits"][0]["summary"], "Fix it");
    assert_eq!(diff["files"][0]["path"], "src/lib.rs");
    assert_eq!(diff["files"][0]["patch"], "@@ -1 +1,2 @@");
    assert_eq!(diff["truncated"], false);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repositorys_head_is_read_from_its_host(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let (_, repositories) = get(&fixture.app, "/v1/repositories").await;
    let repository_id = repositories["repositories"][0]["id"].as_str().unwrap();
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/git/ref/heads/main"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ref": "refs/heads/main",
            "object": {"sha": RESULT_SHA, "type": "commit"},
        })))
        .mount(&fixture.server)
        .await;

    let (status, head) = get(
        &fixture.app,
        &format!("/v1/repositories/{repository_id}/head"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{head}");
    assert_eq!(head["ref"], "refs/heads/main");
    assert_eq!(head["sha"], RESULT_SHA);
    assert_eq!(head["target"], "acme/app");
    let (status, _) = get_as(
        &fixture.app,
        &fixture.token,
        &format!("/v1/repositories/{repository_id}/head"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "agents do not create tasks");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_operator_sets_a_repositorys_integration_policy(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let (_, repositories) = get(&fixture.app, "/v1/repositories").await;
    let repository_id = repositories["repositories"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(repositories["repositories"][0]["required_approvals"], 1);

    let request = |body: Value, key: &'static str| {
        let app = fixture.app.clone();
        let path = format!("/v1/repositories/{repository_id}");
        async move {
            let response = tower::ServiceExt::oneshot(
                app,
                axum::http::Request::patch(path)
                    .header("content-type", "application/json")
                    .header("idempotency-key", key)
                    .header(
                        "authorization",
                        format!("Bearer {}", crate::routes::TEST_OPERATOR_TOKEN),
                    )
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };

    let (status, updated) = request(
        json!({"required_approvals": 2, "merge_method": "squash"}),
        "policy-1",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["required_approvals"], 2);
    assert_eq!(updated["merge_method"], "squash");

    let (status, refused) = request(json!({"required_approvals": 11}), "policy-2").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
}

async fn first_repository_id(fixture: &Proposal) -> String {
    let (_, repositories) = get(&fixture.app, "/v1/repositories").await;
    repositories["repositories"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn host_has_main_at(fixture: &Proposal, sha: &str) {
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/git/ref/heads/main"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ref": "refs/heads/main",
            "object": {"sha": sha, "type": "commit"},
        })))
        .expect(1)
        .mount(&fixture.server)
        .await;
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_directory_is_listed_at_the_commit_its_branch_pointed_to(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let repository_id = first_repository_id(&fixture).await;
    host_has_main_at(&fixture, &RESULT_SHA.to_ascii_uppercase()).await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/contents/src"))
        .and(query_param("ref", RESULT_SHA))
        .and(header("authorization", "Bearer ghp_test_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"name": "lib.rs", "path": "src/lib.rs", "type": "file", "size": 12, "sha": "d".repeat(40)},
            {"name": "util", "path": "src/util", "type": "dir", "size": 0, "sha": "e".repeat(40)},
        ])))
        .expect(1)
        .mount(&fixture.server)
        .await;

    let (status, tree) = get(
        &fixture.app,
        &format!("/v1/repositories/{repository_id}/tree?path=src"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{tree}");
    assert_eq!(
        tree["commit_sha"], RESULT_SHA,
        "the branch is pinned, lower-cased"
    );
    assert_eq!(tree["path"], "src");
    assert_eq!(tree["entries"][0]["name"], "util", "directories come first");
    assert_eq!(tree["entries"][0]["kind"], "directory");
    assert_eq!(tree["entries"][1]["name"], "lib.rs");
    assert_eq!(tree["entries"][1]["size"], 12);
    assert_eq!(tree["truncated"], false);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_commit_given_as_the_ref_is_used_as_it_is(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let repository_id = first_repository_id(&fixture).await;
    // No branch lookup is mounted: resolving a branch would fail the request.
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/contents/src/lib.rs"))
        .and(query_param("ref", BASE_SHA))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "file", "name": "lib.rs", "path": "src/lib.rs",
            "sha": "d".repeat(40), "size": 13, "encoding": "base64",
            "content": "Zm4gbWFpbigpIHt9Cg==\n",
        })))
        .expect(1)
        .mount(&fixture.server)
        .await;

    let (status, file) = get(
        &fixture.app,
        &format!("/v1/repositories/{repository_id}/file?path=src/lib.rs&ref={BASE_SHA}"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(file["commit_sha"], BASE_SHA);
    assert_eq!(file["content"], "fn main() {}\n");
    assert_eq!(file["omitted"], Value::Null);
    assert_eq!(file["size"], 13);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_file_too_large_to_show_says_so_instead_of_failing(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let repository_id = first_repository_id(&fixture).await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/contents/big.bin"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "file", "name": "big.bin", "path": "big.bin",
            "sha": "d".repeat(40), "size": 3_000_000, "encoding": "none", "content": "",
        })))
        .mount(&fixture.server)
        .await;

    let (status, file) = get(
        &fixture.app,
        &format!("/v1/repositories/{repository_id}/file?path=big.bin&ref={BASE_SHA}"),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(file["content"], Value::Null);
    assert_eq!(file["omitted"], "too_large");
    assert_eq!(file["size"], 3_000_000);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn reading_code_is_for_operators_and_never_for_agents(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let repository_id = first_repository_id(&fixture).await;

    for route in ["tree", "file"] {
        let (status, _) = get_as(
            &fixture.app,
            &fixture.token,
            &format!("/v1/repositories/{repository_id}/{route}?ref={BASE_SHA}"),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{route}");
    }
    assert!(fixture.server.received_requests().await.unwrap().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn unsafe_paths_and_refs_are_refused_before_the_host_is_asked(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let repository_id = first_repository_id(&fixture).await;

    for query in [
        "path=..%2Fsecret",
        "path=%2Fetc%2Fpasswd",
        "path=src%2F%2Flib.rs",
        "path=src%5Clib.rs",
        "ref=--upload-pack%3Dx",
        "ref=refs%2Fheads%2F..%2Fx",
        "unknown=1",
    ] {
        for route in ["tree", "file"] {
            let (status, error) = get(
                &fixture.app,
                &format!("/v1/repositories/{repository_id}/{route}?{query}"),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{route} {query}: {error}");
        }
    }
    assert!(fixture.server.received_requests().await.unwrap().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_without_a_connection_cannot_be_browsed(pool: PgPool) {
    let fixture = Proposal::new(pool, None).await;
    let repository_id = first_repository_id(&fixture).await;

    let (status, error) = get(
        &fixture.app,
        &format!("/v1/repositories/{repository_id}/tree"),
    )
    .await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["code"], "UNSUPPORTED_OPERATION");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_path_that_does_not_exist_is_not_found(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    let repository_id = first_repository_id(&fixture).await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/app/contents/nowhere"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})))
        .mount(&fixture.server)
        .await;

    let (status, error) = get(
        &fixture.app,
        &format!("/v1/repositories/{repository_id}/tree?path=nowhere&ref={BASE_SHA}"),
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
}

impl Proposal {
    /// An agent of the project that offers `roles`, and its token.
    async fn verifier(&self, name: &str, roles: &[&str]) -> (String, String) {
        let (agent_id, token) = agent_token(&self.app, &self.project_id, name).await;
        for role in roles {
            let (status, tag) = send(
                &self.app,
                Method::PUT,
                &format!("/v1/tags/agent/{agent_id}/io.magentos.agent.label.role.{role}"),
                Some(TEST_OPERATOR_TOKEN),
                Some(&format!("tag-{name}-{role}")),
                Some(json!({"value": ""})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{tag}");
        }
        (agent_id, token)
    }

    /// The verification tasks of the change, by kind.
    async fn verification_tasks(&self, kind: &str) -> Vec<String> {
        sqlx::query_scalar::<_, uuid::Uuid>(
            "SELECT id FROM tasks WHERE kind = $1 AND verifies_change_id IS NOT NULL ORDER BY id",
        )
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .unwrap()
        .into_iter()
        .map(|id| id.to_string())
        .collect()
    }

    async fn claim_as(&self, token: &str, task_id: &str, key: &str) -> (StatusCode, Value) {
        post_as(
            &self.app,
            token,
            &format!("/v1/tasks/{task_id}/claim"),
            key,
            json!({"requested_lease_seconds": 60}),
        )
        .await
    }

    async fn submit_as(
        &self,
        token: &str,
        task_id: &str,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        post_as(
            &self.app,
            token,
            &format!("/v1/tasks/{task_id}/verification"),
            key,
            body,
        )
        .await
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn agents_alone_test_and_review_a_change_and_the_worker_merges_it(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    // No operator approval is asked, so agents can decide.
    sqlx::query("UPDATE repositories SET required_approvals = 0")
        .execute(&fixture.pool)
        .await
        .unwrap();
    let (_, repositories) = get(&fixture.app, "/v1/repositories").await;
    let repository_id = repositories["repositories"][0]["id"].as_str().unwrap();
    let (status, settings) = put(
        &fixture.app,
        &format!("/v1/verification/repository/{repository_id}"),
        Some("verification"),
        json!({
            "agent_reviewers": 2, "quorum": 2, "human_approvals": 0,
            "tests": true, "container_required": false,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{settings}");

    let change_id = fixture.proposed().await;
    let tests = fixture.verification_tasks("test").await;
    let reviews = fixture.verification_tasks("review").await;
    assert_eq!((tests.len(), reviews.len()), (1, 2));

    // Matching: the author never opted in, and an agent with the other role
    // cannot take a task by id either.
    let (status, refused) = fixture
        .claim_as(&fixture.token, &reviews[0], "author")
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (_, tester_token) = fixture.verifier("tester", &["test"]).await;
    let (status, refused) = fixture
        .claim_as(&tester_token, &reviews[0], "wrong-role")
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    // A reviewer who also offers `review` cannot take their own change either:
    // the author is excluded even when it opts in.
    sqlx::query(
        "INSERT INTO resource_tags (id, agent_id, key, value)
         SELECT gen_random_uuid(), proposed_by, 'io.magentos.agent.label.role.review', ''
         FROM changes",
    )
    .execute(&fixture.pool)
    .await
    .unwrap();
    let (status, refused) = fixture
        .claim_as(&fixture.token, &reviews[0], "author-2")
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");

    // The test reports in two steps, then the reviewers answer.
    let (status, lease) = fixture
        .claim_as(&tester_token, &tests[0], "claim-test")
        .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let checks = |clippy: &str| {
        json!([
            {"name": "fmt", "status": "passed", "tail": "", "duration_ms": 2000},
            {"name": "clippy", "status": clippy, "tail": "", "duration_ms": 41000},
            {"name": "test", "status": "passed", "tail": "", "duration_ms": 72000},
        ])
    };
    let test_body = |clippy: &str, done: bool| {
        json!({
            "lease_epoch": 1, "role": "test", "commit_sha": RESULT_SHA,
            "container": true, "checks": checks(clippy), "done": done,
        })
    };
    let (status, progress) = fixture
        .submit_as(
            &tester_token,
            &tests[0],
            "test-1",
            test_body("running", false),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{progress}");
    let (status, done) = fixture
        .submit_as(
            &tester_token,
            &tests[0],
            "test-2",
            test_body("passed", true),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    // The test ended its task: nothing more can be reported on it.
    let (status, late) = fixture
        .submit_as(
            &tester_token,
            &tests[0],
            "test-3",
            test_body("passed", true),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");

    for (index, review) in reviews.iter().enumerate() {
        let (_, token) = fixture
            .verifier(&format!("reviewer-{index}"), &["review"])
            .await;
        let (status, lease) = fixture
            .claim_as(&token, review, &format!("claim-{index}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{lease}");
        let (status, answer) = fixture
            .submit_as(
                &token,
                review,
                &format!("review-{index}"),
                json!({
                    "lease_epoch": 1, "role": "review", "commit_sha": RESULT_SHA,
                    "approved": true, "findings": [],
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    let (status, verification) = get_as(
        &fixture.app,
        &fixture.token,
        &format!("/v1/changes/{change_id}/verification"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{verification}");
    assert_eq!(verification["state"], "passed", "{verification}");
    assert_eq!(verification["settings"]["quorum"], 2);
    assert_eq!(verification["tests"][0]["container"], true);
    assert_eq!(verification["tests"][0]["checks"][1]["name"], "clippy");
    assert_eq!(verification["reviews"].as_array().unwrap().len(), 2);
    fixture.host_opens_pull_requests().await;
    fixture.checks_conclude("success").await;
    Mock::given(method("PUT"))
        .and(path("/repos/acme/app/pulls/7/merge"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"sha": MERGE_SHA, "merged": true})),
        )
        .expect(1)
        .mount(&fixture.server)
        .await;
    fixture.worker().drain().await.unwrap();

    let (_, integration) = get(
        &fixture.app,
        &format!("/v1/changes/{change_id}/integration"),
    )
    .await;
    assert_eq!(integration["status"], "integrated", "{integration}");
    assert_eq!(fixture.task_status().await, "completed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_failed_check_in_a_test_sends_the_change_back_with_what_failed(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    sqlx::query("UPDATE repositories SET required_approvals = 0")
        .execute(&fixture.pool)
        .await
        .unwrap();
    let (_, repositories) = get(&fixture.app, "/v1/repositories").await;
    let repository_id = repositories["repositories"][0]["id"].as_str().unwrap();
    let (status, _) = put(
        &fixture.app,
        &format!("/v1/verification/repository/{repository_id}"),
        Some("verification"),
        json!({
            "agent_reviewers": 0, "quorum": 0, "human_approvals": 0,
            "tests": true, "container_required": false,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let change_id = fixture.proposed().await;
    let tests = fixture.verification_tasks("test").await;
    let (_, tester_token) = fixture.verifier("tester", &["test"]).await;
    let (status, lease) = fixture.claim_as(&tester_token, &tests[0], "claim").await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let (status, answer) = fixture
        .submit_as(
            &tester_token,
            &tests[0],
            "failed",
            json!({
                "lease_epoch": 1, "role": "test", "commit_sha": RESULT_SHA,
                "container": false, "done": true,
                "checks": [
                    {"name": "fmt", "status": "passed"},
                    {"name": "clippy", "status": "failed", "tail": "unused variable"},
                ],
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    fixture.host_opens_pull_requests().await;
    fixture.checks_conclude("success").await;

    fixture.worker().drain().await.unwrap();

    let (_, integration) = get(
        &fixture.app,
        &format!("/v1/changes/{change_id}/integration"),
    )
    .await;
    assert_eq!(integration["status"], "rejected", "{integration}");
    assert!(
        integration["outcome"]
            .as_str()
            .unwrap()
            .contains("clippy failed: unused variable"),
        "{integration}"
    );
    assert_eq!(fixture.task_status().await, "ready");
}
