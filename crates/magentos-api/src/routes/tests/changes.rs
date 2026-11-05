//! HTTP-level tests for proposing and reading changes.
//!
//! The Git host is a mock server, so these tests prove what Magentos asks of
//! the host and in which order, not how GitHub itself behaves.

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path},
};

use super::{
    app, get, offline_app, post, project_body, seed_owner, seed_tracker_connection, tracker_app,
};

const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RESULT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BRANCH: &str = "magentos/task-1";

/// A task leased by `agent` at epoch 1 whose repository lives on a mock GitHub.
struct Proposal {
    pool: PgPool,
    app: Router,
    server: MockServer,
    task_id: String,
    agent: Uuid,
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
        let agent = Uuid::new_v4();
        let (status, lease) = post(
            &app,
            &format!("/v1/tasks/{task_id}/claim"),
            Some("claim"),
            json!({"agent_id": agent, "requested_lease_seconds": 60}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{lease}");
        Self {
            pool,
            app,
            server,
            task_id,
            agent,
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
            "agent_id": self.agent,
            "lease_epoch": epoch,
            "result_sha": RESULT_SHA,
            "branch": BRANCH,
        })
    }

    async fn propose(&self, key: &str, body: Value) -> (StatusCode, Value) {
        post(
            &self.app,
            &format!("/v1/tasks/{}/changes", self.task_id),
            Some(key),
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

#[sqlx::test(migrations = "../../migrations")]
async fn a_proposal_is_verified_with_the_host_then_recorded(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;

    let (status, change) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::CREATED, "{change}");
    assert_eq!(change["task_id"], fixture.task_id.as_str());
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
}

#[sqlx::test(migrations = "../../migrations")]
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

#[sqlx::test(migrations = "../../migrations")]
async fn a_key_reused_for_another_request_conflicts(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;
    fixture.propose("propose-1", fixture.body(1)).await;
    let other = json!({
        "agent_id": fixture.agent,
        "lease_epoch": 1,
        "result_sha": "c".repeat(40),
        "branch": BRANCH,
    });

    let (status, error) = fixture.propose("propose-1", other).await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_KEY_REUSED");
}

#[sqlx::test(migrations = "../../migrations")]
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

#[sqlx::test(migrations = "../../migrations")]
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

#[sqlx::test(migrations = "../../migrations")]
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

#[sqlx::test(migrations = "../../migrations")]
async fn a_caller_without_a_valid_lease_cannot_make_the_host_answer(pool: PgPool) {
    let fixture = Proposal::github(pool).await;
    fixture.host_reports(RESULT_SHA, "ahead").await;

    let (stale_status, stale) = fixture.propose("stale", fixture.body(7)).await;
    let stranger = json!({
        "agent_id": Uuid::new_v4(),
        "lease_epoch": 1,
        "result_sha": RESULT_SHA,
        "branch": BRANCH,
    });
    let (stranger_status, other) = fixture.propose("stranger", stranger).await;

    assert_eq!(stale_status, StatusCode::CONFLICT);
    assert_eq!(stale["code"], "STALE_LEASE");
    assert_eq!(stranger_status, StatusCode::CONFLICT);
    assert_eq!(other["code"], "CONFLICT");
    assert_eq!(fixture.host_calls().await, 0, "no credential was used");
    assert_eq!(fixture.change_count().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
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

#[sqlx::test(migrations = "../../migrations")]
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

#[sqlx::test(migrations = "../../migrations")]
async fn a_repository_without_a_connection_cannot_have_its_branch_verified(pool: PgPool) {
    let fixture = Proposal::new(pool, None).await;

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["code"], "UNSUPPORTED_OPERATION");
    assert_eq!(fixture.change_count().await, 0);
    assert_eq!(fixture.task_status().await, "claimed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_provider_without_git_host_support_cannot_have_its_branch_verified(pool: PgPool) {
    // GitLab accepts a token connection but has no Git host adapter yet.
    let fixture = Proposal::new(pool, Some("gitlab")).await;

    let (status, error) = fixture.propose("propose-1", fixture.body(1)).await;

    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["code"], "UNSUPPORTED_OPERATION");
    assert_eq!(fixture.change_count().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn proposing_for_a_missing_task_or_reading_a_missing_change_is_not_found(pool: PgPool) {
    let app = app(pool);
    let body = json!({
        "agent_id": Uuid::new_v4(),
        "lease_epoch": 1,
        "result_sha": RESULT_SHA,
        "branch": BRANCH,
    });

    let (status, error) = post(
        &app,
        &format!("/v1/tasks/{}/changes", Uuid::new_v4()),
        Some("propose-1"),
        body,
    )
    .await;
    let (read_status, read_error) = get(&app, &format!("/v1/changes/{}", Uuid::new_v4())).await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(read_status, StatusCode::NOT_FOUND, "{read_error}");
    assert_eq!(read_error["code"], "NOT_FOUND");
}

#[tokio::test]
async fn change_proposals_are_validated_before_storage() {
    let app = offline_app();
    let path = format!("/v1/tasks/{}/changes", Uuid::new_v4());
    let with = |field: &str, value: Value| {
        let mut body = json!({
            "agent_id": Uuid::new_v4(),
            "lease_epoch": 1,
            "result_sha": RESULT_SHA,
            "branch": BRANCH,
        });
        body[field] = value;
        body
    };

    for (label, body) in [
        ("epoch", with("lease_epoch", json!(0))),
        ("sha", with("result_sha", json!("not-a-sha"))),
        ("branch option", with("branch", json!("--upload-pack=x"))),
        ("full ref", with("branch", json!("refs/heads/main"))),
    ] {
        let (status, error) = post(&app, &path, Some("propose-1"), body).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {error}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{label}");
    }
}
