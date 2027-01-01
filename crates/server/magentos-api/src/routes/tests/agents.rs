//! HTTP-level tests for authentication and the route policy.

use axum::{
    Router,
    http::{Method, StatusCode},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use magentos_storage::SecretCipher;

use super::{
    TEST_OPERATOR_TOKEN, TEST_ROOT_KEY, agent_token, app, bare_app, get, get_as, offline_app, post,
    post_as, project_body, seed_owner, seed_repository, send, test_identity,
};

/// One route of every `/v1` resource family, with concrete identifiers.
fn every_v1_route() -> Vec<(Method, String)> {
    let id = Uuid::new_v4();
    [
        (Method::GET, "/v1/organizations".to_owned()),
        (Method::POST, "/v1/organizations".to_owned()),
        (Method::GET, format!("/v1/organizations/{id}")),
        (Method::DELETE, format!("/v1/organizations/{id}")),
        (Method::PATCH, format!("/v1/organizations/{id}")),
        (Method::PATCH, format!("/v1/groups/{id}")),
        (Method::POST, format!("/v1/groups/{id}/move")),
        (Method::PATCH, format!("/v1/connections/{id}")),
        (Method::GET, format!("/v1/projects/{id}/move?user_id={id}")),
        (Method::POST, format!("/v1/projects/{id}/move")),
        (
            Method::GET,
            format!("/v1/repositories/{id}/move?project_id={id}"),
        ),
        (Method::POST, format!("/v1/repositories/{id}/move")),
        (Method::GET, "/v1/users".to_owned()),
        (Method::GET, format!("/v1/users/{id}")),
        (Method::GET, "/v1/groups".to_owned()),
        (Method::POST, "/v1/groups".to_owned()),
        (Method::GET, format!("/v1/groups/{id}/members")),
        (Method::PUT, format!("/v1/groups/{id}/members/{id}")),
        (Method::GET, "/v1/projects".to_owned()),
        (Method::POST, "/v1/projects".to_owned()),
        (Method::GET, format!("/v1/projects/{id}")),
        (Method::PATCH, format!("/v1/projects/{id}")),
        (Method::PATCH, format!("/v1/tasks/{id}")),
        (Method::GET, format!("/v1/projects/{id}/agents")),
        (Method::POST, format!("/v1/projects/{id}/agents")),
        (Method::PATCH, format!("/v1/agents/{id}")),
        (Method::POST, format!("/v1/agents/{id}/disable")),
        (Method::GET, "/v1/runner-hosts".to_owned()),
        (Method::GET, format!("/v1/runner-hosts/{id}")),
        (Method::PUT, format!("/v1/runner-hosts/{id}")),
        (Method::PUT, format!("/v1/runner-hosts/{id}/availability")),
        (Method::GET, format!("/v1/projects/{id}/placement-policy")),
        (Method::PUT, format!("/v1/projects/{id}/placement-policy")),
        (
            Method::POST,
            format!("/v1/projects/{id}/placement/simulate"),
        ),
        (Method::GET, "/v1/repositories".to_owned()),
        (Method::POST, "/v1/repositories".to_owned()),
        (Method::GET, format!("/v1/repositories/{id}")),
        (Method::PUT, format!("/v1/repositories/{id}/connection")),
        (Method::GET, "/v1/connections".to_owned()),
        (Method::POST, "/v1/connections".to_owned()),
        (Method::GET, format!("/v1/connections/{id}")),
        (Method::GET, format!("/v1/connections/{id}/discover")),
        (Method::GET, format!("/v1/connections/{id}/issues")),
        (Method::POST, "/v1/connections/oauth/authorize".to_owned()),
        (Method::POST, "/v1/connections/oauth/device".to_owned()),
        (Method::POST, "/v1/connections/oauth/device/poll".to_owned()),
        (Method::GET, "/v1/tasks".to_owned()),
        (Method::POST, "/v1/tasks".to_owned()),
        (Method::GET, format!("/v1/tasks/{id}")),
        (Method::DELETE, format!("/v1/tasks/{id}")),
        (Method::POST, "/v1/tasks/next".to_owned()),
        (Method::POST, format!("/v1/tasks/{id}/claim")),
        (Method::POST, format!("/v1/tasks/{id}/renew")),
        (Method::POST, format!("/v1/tasks/{id}/release")),
        (Method::GET, format!("/v1/tasks/{id}/secrets?lease_epoch=1")),
        (Method::GET, format!("/v1/projects/{id}/secrets")),
        (Method::PUT, format!("/v1/organizations/{id}/secrets/KEY")),
        (Method::DELETE, format!("/v1/users/{id}/secrets/KEY")),
        (Method::POST, format!("/v1/tasks/{id}/changes")),
        (Method::GET, format!("/v1/changes?task_id={id}")),
        (Method::GET, format!("/v1/changes/{id}")),
        (Method::GET, format!("/v1/tree/project/{id}")),
        (Method::GET, format!("/v1/tags/task/{id}")),
        (Method::PUT, format!("/v1/tags/task/{id}/team")),
        (Method::GET, "/v1/logs".to_owned()),
        (Method::GET, "/v1/logs/stream".to_owned()),
        (Method::POST, format!("/v1/tasks/{id}/reports")),
        (Method::GET, format!("/v1/tasks/{id}/output")),
        (Method::GET, format!("/v1/tasks/{id}/output/stream")),
        (Method::GET, "/v1/attempts".to_owned()),
        (Method::GET, "/v1/attempts/stream".to_owned()),
        (Method::GET, "/v1/agents/me/signals".to_owned()),
        (Method::POST, format!("/v1/agents/{id}/commands")),
        (Method::GET, "/v1/agent-drains".to_owned()),
        (Method::GET, format!("/v1/tasks/{id}/messages")),
        (Method::POST, format!("/v1/tasks/{id}/messages")),
        (Method::GET, format!("/v1/logs/task/{id}")),
    ]
    .into()
}

#[tokio::test]
async fn every_v1_route_requires_a_bearer_token() {
    let app = bare_app(PgPool::connect_lazy("postgres://offline.invalid/magentos").unwrap());

    for (method, path) in every_v1_route() {
        let (status, error) = send(
            &app,
            method.clone(),
            &path,
            None,
            Some("key"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_eq!(error["code"], "UNAUTHENTICATED", "{method} {path}");

        for malformed in [
            "Basic b3BlcmF0b3I6c2VjcmV0",
            "Bearer",
            "Bearer ",
            TEST_OPERATOR_TOKEN,
        ] {
            let response = tower::ServiceExt::oneshot(
                app.clone(),
                axum::http::Request::builder()
                    .method(method.clone())
                    .uri(&path)
                    .header("authorization", malformed)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{method} {path} with {malformed:?}"
            );
        }
    }

    // A token that is neither the operator's nor shaped like an agent's is
    // refused without a database round trip.
    let (status, _) = send(
        &app,
        Method::GET,
        "/v1/tasks",
        Some("not-a-token"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(&app, Method::GET, "/healthz", None, None, None).await;
    assert!(status.is_success(), "health checks stay open: {status}");
}

/// A project with a repository and one ready task, plus an agent of it.
pub(super) struct World {
    pub(super) app: Router,
    pub(super) pool: PgPool,
    pub(super) project_id: String,
    pub(super) repository_id: String,
    pub(super) task_id: String,
    pub(super) token: String,
}

pub(super) async fn world(pool: PgPool) -> World {
    seed_owner(&pool).await;
    let app = app(pool.clone());
    let (project_id, _, repository_id) = seed_repository(&app).await;
    let (status, task) = post(
        &app,
        "/v1/tasks",
        Some("task"),
        json!({"repository_id": repository_id, "title": "t", "base_sha": "a".repeat(40)}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let (_, token) = agent_token(&app, &project_id, "agent").await;
    World {
        app,
        pool,
        project_id,
        repository_id,
        task_id: task["id"].as_str().unwrap().to_owned(),
        token,
    }
}

impl World {
    async fn claim_as(&self, token: &str, key: &str) -> (StatusCode, Value) {
        post_as(
            &self.app,
            token,
            &format!("/v1/tasks/{}/claim", self.task_id),
            key,
            json!({"requested_lease_seconds": 60}),
        )
        .await
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_sees_and_claims_only_its_own_projects_tasks(pool: PgPool) {
    let world = world(pool).await;
    let (_, other_project) = post(
        &world.app,
        "/v1/projects",
        Some("other"),
        project_body("beta"),
    )
    .await;
    let (_, outsider) = agent_token(
        &world.app,
        other_project["id"].as_str().unwrap(),
        "outsider",
    )
    .await;
    let task = format!("/v1/tasks/{}", world.task_id);

    let (status, error) = get_as(&world.app, &outsider, &task).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    let (status, _) = world.claim_as(&outsider, "claim").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, listed) = get_as(&world.app, &outsider, "/v1/tasks").await;
    assert!(listed["tasks"].as_array().unwrap().is_empty());

    let (status, own) = get_as(&world.app, &world.token, &task).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    let (_, listed) = get_as(&world.app, &world.token, "/v1/tasks").await;
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_token_is_refused_on_operator_routes(pool: PgPool) {
    let world = world(pool).await;
    let (agent_id, _) = agent_token(&world.app, &world.project_id, "second").await;

    for (method, path, body) in [
        (
            Method::POST,
            "/v1/tasks".to_owned(),
            json!({"repository_id": world.repository_id, "title": "t", "base_sha": "a".repeat(40)}),
        ),
        (
            Method::PATCH,
            format!("/v1/agents/{agent_id}"),
            json!({"model": "gpt-5"}),
        ),
        (
            Method::PUT,
            format!("/v1/repositories/{}/connection", world.repository_id),
            json!({"connection_id": null}),
        ),
        (
            Method::DELETE,
            format!("/v1/tasks/{}", world.task_id),
            json!({}),
        ),
        (Method::GET, "/v1/logs".to_owned(), json!({})),
        (Method::GET, "/v1/logs/stream".to_owned(), json!({})),
        (
            Method::GET,
            format!("/v1/connections/{}", Uuid::new_v4()),
            json!({}),
        ),
    ] {
        let (status, error) = send(
            &world.app,
            method.clone(),
            &path,
            Some(&world.token),
            Some("key"),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {error}");
        assert_eq!(error["code"], "FORBIDDEN");
    }

    // The operator holds no lease: claiming needs an agent token.
    let (status, error) = post(
        &world.app,
        &format!("/v1/tasks/{}/claim", world.task_id),
        Some("operator-claim"),
        json!({"requested_lease_seconds": 60}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_asks_for_the_next_task_and_the_operator_cannot(pool: PgPool) {
    let world = world(pool).await;

    let (status, next) = post_as(
        &world.app,
        &world.token,
        "/v1/tasks/next",
        "next-1",
        json!({"requested_lease_seconds": 60}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["claimed"]["lease"]["task_id"], world.task_id.as_str());
    assert_eq!(next["claimed"]["lease"]["lease_epoch"], 1);
    assert_eq!(next["claimed"]["task"]["id"], world.task_id.as_str());
    assert_eq!(next["claimed"]["task"]["status"], "claimed");

    let (status, empty) = post_as(
        &world.app,
        &world.token,
        "/v1/tasks/next",
        "next-2",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty, json!({"claimed": null}));

    let (status, error) = send(
        &world.app,
        Method::POST,
        "/v1/tasks/next",
        Some(&world.token),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let (status, error) = post_as(
        &world.app,
        &world.token,
        "/v1/tasks/next",
        "next-3",
        json!({"task_id": world.task_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the server picks: {error}");

    let (status, error) = post(&world.app, "/v1/tasks/next", Some("operator"), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_the_operator_tags_an_agent(pool: PgPool) {
    let world = world(pool).await;
    let (agent_id, _) = agent_token(&world.app, &world.project_id, "second").await;
    let path = format!("/v1/tags/agent/{agent_id}/requires.lang");

    let (status, error) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(&world.token),
        Some("agent-tag"),
        Some(json!({"value": "rust"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");

    let (status, tag) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("operator-tag"),
        Some(json!({"value": "rust"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tag}");
    let (status, listed) = get(&world.app, &format!("/v1/tags/agent/{agent_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["tags"][0]["key"], "requires.lang");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_tokens_the_identity_service_vouches_for_are_accepted(pool: PgPool) {
    let world = world(pool.clone()).await;
    // A key the identity service never issued, revoked, or whose agent it
    // disabled: the exchange refuses it.
    let (status, error) = get_as(
        &world.app,
        "mag_Abcdefgh_unknownunknownunknownunknownu",
        "/v1/tasks",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{error}");
    assert_eq!(error["code"], "UNAUTHENTICATED");

    // An access token signed by another issuer.
    let stranger = magentos_auth_token::testing::TestIssuer::new().operator_token();
    let (status, _) = get_as(&world.app, &stranger, "/v1/tasks").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The identity service's own access tokens need no exchange.
    let operator = crate::routes::test_identity().operator_token();
    let (status, _) = get_as(&world.app, &operator, "/v1/tasks").await;
    assert_eq!(status, StatusCode::OK);
}

/// An identity service that cannot be reached.
struct Unreachable;

#[async_trait::async_trait]
impl magentos_auth_token::CredentialExchange for Unreachable {
    async fn exchange(
        &self,
        _credential: &str,
    ) -> Result<magentos_auth_token::ExchangedToken, magentos_auth_token::ExchangeError> {
        Err(magentos_auth_token::ExchangeError::Unavailable(
            "connection refused".to_owned(),
        ))
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_unreachable_identity_service_is_a_retryable_outage(pool: PgPool) {
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let authenticator = std::sync::Arc::new(magentos_auth_token::Authenticator::new(
        crate::routes::test_identity().verifier(),
        std::sync::Arc::new(Unreachable),
    ));
    let app = crate::routes::router(crate::state::AppState::with_policy(
        pool,
        cipher,
        magentos_domain::BaseUrlPolicy::default(),
        authenticator,
        tokio::sync::watch::channel(false).1,
    ));

    let (status, error) = get_as(&app, TEST_OPERATOR_TOKEN, "/v1/tasks").await;

    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{error}");
    assert_eq!(error["code"], "IDENTITY_UNAVAILABLE");
    assert_eq!(error["retryable"], true);
    // Access tokens still verify against the cached keys.
    let operator = crate::routes::test_identity().operator_token();
    assert_eq!(get_as(&app, &operator, "/v1/tasks").await.0, StatusCode::OK);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn one_agent_never_replays_another_agents_key(pool: PgPool) {
    let world = world(pool).await;
    let (_, other) = agent_token(&world.app, &world.project_id, "other").await;

    let (status, lease) = world.claim_as(&world.token, "shared-key").await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let (status, error) = world.claim_as(&other, "shared-key").await;

    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "a new command, not the first agent's lease"
    );
    assert_eq!(error["code"], "CONFLICT");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn lease_and_proposal_requests_are_validated(pool: PgPool) {
    let world = world(pool).await;
    let task = format!("/v1/tasks/{}", world.task_id);
    let proposal = |field: &str, value: Value| {
        let mut body = json!({
            "lease_epoch": 1,
            "result_sha": "b".repeat(40),
            "branch": "magentos/task-1",
        });
        body[field] = value;
        body
    };

    for (label, path, body) in [
        ("zero lease", "claim", json!({"requested_lease_seconds": 0})),
        (
            "claim naming an agent",
            "claim",
            json!({"agent_id": Uuid::new_v4(), "requested_lease_seconds": 60}),
        ),
        (
            "renew epoch",
            "renew",
            json!({"lease_epoch": 0, "requested_lease_seconds": 60}),
        ),
        ("release epoch", "release", json!({"lease_epoch": -1})),
        (
            "propose epoch",
            "changes",
            proposal("lease_epoch", json!(0)),
        ),
        (
            "propose sha",
            "changes",
            proposal("result_sha", json!("not-a-sha")),
        ),
        (
            "branch option",
            "changes",
            proposal("branch", json!("--upload-pack=x")),
        ),
        (
            "full ref",
            "changes",
            proposal("branch", json!("refs/heads/main")),
        ),
        (
            "propose naming an agent",
            "changes",
            proposal("agent_id", json!(Uuid::new_v4())),
        ),
    ] {
        let (status, error) = post_as(
            &world.app,
            &world.token,
            &format!("{task}/{path}"),
            "key",
            body,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {error}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{label}");
    }

    for path in ["claim", "renew", "release", "changes"] {
        let (status, error) = send(
            &world.app,
            Method::POST,
            &format!("{task}/{path}"),
            Some(&world.token),
            None,
            Some(proposal("lease_epoch", json!(1))),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{path} without a key: {error}"
        );
    }

    let missing = Uuid::new_v4();
    let (status, _) = post_as(
        &world.app,
        &world.token,
        &format!("/v1/tasks/{missing}/claim"),
        "missing",
        json!({"requested_lease_seconds": 60}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post_as(
        &world.app,
        &world.token,
        &format!("/v1/tasks/{missing}/changes"),
        "missing",
        proposal("lease_epoch", json!(1)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, error) = get_as(&world.app, &world.token, &format!("/v1/changes/{missing}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "NOT_FOUND");
}

#[tokio::test]
async fn agent_requests_are_validated_before_storage() {
    let app = offline_app();

    let (status, error) = post(
        &app,
        &format!("/v1/projects/{}/agents", Uuid::new_v4()),
        Some("key"),
        json!({"name": "  "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let (status, _) = post(
        &app,
        &format!("/v1/projects/{}/agents", Uuid::new_v4()),
        Some("key"),
        json!({"name": "a", "role": "admin"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "unknown fields are refused"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn me_describes_the_caller_and_what_it_may_do(pool: PgPool) {
    let world = world(pool).await;

    let response = tower::ServiceExt::oneshot(
        world.app.clone(),
        axum::http::Request::get("/v1/me")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let operator: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(operator["principal"], json!({"kind": "operator"}));
    assert_eq!(operator["server_version"], env!("CARGO_PKG_VERSION"));
    let capabilities =
        |me: &Value| -> Vec<String> { serde_json::from_value(me["capabilities"].clone()).unwrap() };
    assert!(capabilities(&operator).contains(&"io.magentos.task.release_any".to_owned()));
    assert!(!capabilities(&operator).contains(&"io.magentos.task.lease".to_owned()));

    let (status, agent) = get_as(&world.app, &world.token, "/v1/me").await;
    assert_eq!(status, StatusCode::OK, "{agent}");
    assert_eq!(agent["principal"]["kind"], "agent");
    assert_eq!(agent["principal"]["project_id"], world.project_id.as_str());
    assert_eq!(
        capabilities(&agent),
        [
            "io.magentos.task.read",
            "io.magentos.task.lease",
            "io.magentos.task.release_own",
            "io.magentos.change.read",
            "io.magentos.change.propose",
            "io.magentos.access.request",
            "io.magentos.exec.run",
        ]
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_operator_releases_a_stuck_agents_lease_by_its_current_epoch(pool: PgPool) {
    let world = world(pool).await;
    let (status, claimed) = world.claim_as(&world.token, "claim").await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    let release = format!("/v1/tasks/{}/release", world.task_id);

    // The listing shows who holds the task without a request per task.
    let (_, listed) = get(&world.app, "/v1/tasks").await;
    let lease = &listed["tasks"][0]["lease"];
    assert_eq!(listed["tasks"][0]["status"], "claimed");
    assert_eq!(lease["epoch"], 1);
    assert!(lease["holder_id"].is_string() && lease["expires_at"].is_string());

    let (status, error) = post(
        &world.app,
        &release,
        Some("stale"),
        json!({"lease_epoch": 2}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "STALE_LEASE");

    let (status, released) = post(
        &world.app,
        &release,
        Some("release"),
        json!({"lease_epoch": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{released}");
    assert_eq!(released["status"], "ready");
    let (status, replayed) = post(
        &world.app,
        &release,
        Some("release"),
        json!({"lease_epoch": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed, released);

    // The release is the operator's, and the event names the holder it ended.
    let actor_kind: String = sqlx::query_scalar(
        "SELECT actor_kind FROM change_log
         WHERE table_name = 'tasks' AND operation = 'tasks.release'",
    )
    .fetch_one(&world.pool)
    .await
    .unwrap();
    assert_eq!(actor_kind, "operator");
    let payload: Value = sqlx::query_scalar(
        "SELECT payload FROM events WHERE event_type = 'io.magentos.task.released.v1'",
    )
    .fetch_one(&world.pool)
    .await
    .unwrap();
    assert_eq!(payload["released_by"], "operator");
    assert_eq!(payload["agent_id"], lease["holder_id"]);

    // The task is free again, and nothing is left to release.
    let (status, claimed) = world.claim_as(&world.token, "claim-again").await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["lease_epoch"], 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_operator_records_a_profile_and_leases_snapshot_it(pool: PgPool) {
    let world = world(pool).await;
    let (status, created) = post(
        &world.app,
        &format!("/v1/projects/{}/agents", world.project_id),
        Some("agent-local"),
        json!({"name": "local", "harness": "opencode", "model": "qwen3-coder-30b"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["harness"], "opencode");
    let agent_id = created["id"].as_str().unwrap().to_owned();
    let token = crate::routes::test_identity().agent_token(
        Uuid::parse_str(&agent_id).unwrap(),
        magentos_contracts::ProjectId(Uuid::parse_str(&world.project_id).unwrap()),
    );

    let (status, claimed) = world.claim_as(&token, "claim").await;
    assert_eq!(status, StatusCode::OK, "{claimed}");

    // Updating the agent afterwards leaves the lease as it was claimed.
    let (status, updated) = send(
        &world.app,
        Method::PATCH,
        &format!("/v1/agents/{agent_id}"),
        None,
        Some("update"),
        Some(json!({"harness": "goose", "model": null})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["harness"], "goose");
    assert_eq!(updated["model"], Value::Null);

    for path in [
        "/v1/tasks".to_owned(),
        format!("/v1/tasks/{}", world.task_id),
    ] {
        let (_, body) = get_as(&world.app, &token, &path).await;
        let lease = if path == "/v1/tasks" {
            &body["tasks"][0]["lease"]
        } else {
            &body["lease"]
        };
        assert_eq!(lease["holder_harness"], "opencode", "{path}");
        assert_eq!(lease["holder_model"], "qwen3-coder-30b", "{path}");
    }

    let payload: Value = sqlx::query_scalar(
        "SELECT payload FROM events WHERE event_type = 'io.magentos.task.claimed.v1'",
    )
    .fetch_one(&world.pool)
    .await
    .unwrap();
    assert_eq!(payload["harness"], "opencode");
    assert_eq!(payload["model"], "qwen3-coder-30b");
    // Consumers place the attempt without looking the task up.
    assert_eq!(payload["project_id"], world.project_id.as_str());
    assert_eq!(payload["repository_id"], world.repository_id.as_str());
    assert_eq!(payload["attempt"], 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_profile_update_is_validated_idempotent_and_operator_only(pool: PgPool) {
    let world = world(pool).await;
    let (agent_id, agent_token) = agent_token(&world.app, &world.project_id, "second").await;
    let path = format!("/v1/agents/{agent_id}");

    // An agent cannot rewrite what it is reported to run on.
    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &path,
        Some(&agent_token),
        Some("self"),
        Some(json!({"model": "frontier"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");

    for body in [
        json!({}),
        json!({"model": ""}),
        json!({"harness": "a".repeat(101)}),
        json!({"model": "line
break"}),
        json!({"name": "renamed"}),
    ] {
        let (status, error) = send(
            &world.app,
            Method::PATCH,
            &path,
            None,
            Some("bad"),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {error}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{body}");
    }

    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &format!("/v1/agents/{}", Uuid::new_v4()),
        None,
        Some("missing"),
        Some(json!({"model": "x"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");

    let patch = |key: &'static str, model: &'static str| {
        send(
            &world.app,
            Method::PATCH,
            &path,
            None,
            Some(key),
            Some(json!({"model": model})),
        )
    };
    let (status, first) = patch("same", "llama-3.3-70b").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, replayed) = patch("same", "llama-3.3-70b").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed, first);
    let (status, error) = patch("same", "another-model").await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &path,
        None,
        None,
        Some(json!({"model": "x"})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an update needs a key: {error}"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_operator_sets_a_project_lease_cap_that_claims_and_renewals_follow(pool: PgPool) {
    let world = world(pool).await;
    let path = format!("/v1/projects/{}", world.project_id);
    let lease_path = |verb: &str| format!("/v1/tasks/{}/{verb}", world.task_id);

    let (_, project) = get(&world.app, &path).await;
    assert_eq!(
        project["max_lease_seconds"], 300,
        "the default is unchanged"
    );

    // An agent cannot raise its own cap.
    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &path,
        Some(&world.token),
        Some("self"),
        Some(json!({"max_lease_seconds": 1800})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");

    for body in [
        json!({}),
        json!({"max_lease_seconds": 0}),
        json!({"max_lease_seconds": 59}),
        json!({"max_lease_seconds": 1801}),
        json!({"max_lease_seconds": -1}),
        json!({"max_lease_seconds": "900"}),
        json!({"max_lease_seconds": 900, "owner": "someone"}),
        json!({"name": "  "}),
    ] {
        let (status, error) = send(
            &world.app,
            Method::PATCH,
            &path,
            None,
            Some("bad"),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {error}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{body}");
    }
    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &format!("/v1/projects/{}", Uuid::new_v4()),
        None,
        Some("missing"),
        Some(json!({"max_lease_seconds": 900})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");

    let patch = |key: &'static str, seconds: u32| {
        send(
            &world.app,
            Method::PATCH,
            &path,
            None,
            Some(key),
            Some(json!({"max_lease_seconds": seconds})),
        )
    };
    let (status, first) = patch("cap", 900).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["max_lease_seconds"], 900);
    let (status, replayed) = patch("cap", 900).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed, first);
    let (status, error) = patch("cap", 600).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (_, project) = get(&world.app, &path).await;
    assert_eq!(project["max_lease_seconds"], 900);

    // A claim that names no duration gets the cap, and says when to renew.
    let (status, claimed) = post_as(
        &world.app,
        &world.token,
        &lease_path("claim"),
        "claim",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["max_lease_seconds"], 900);
    let expires_at: chrono::DateTime<chrono::Utc> =
        claimed["expires_at"].as_str().unwrap().parse().unwrap();
    let renew_before: chrono::DateTime<chrono::Utc> =
        claimed["renew_before"].as_str().unwrap().parse().unwrap();
    assert_eq!((expires_at - renew_before).num_seconds(), 300);

    // A request above the cap is clamped, not refused; zero still is.
    let (status, renewed) = post_as(
        &world.app,
        &world.token,
        &lease_path("renew"),
        "renew",
        json!({"lease_epoch": 1, "requested_lease_seconds": 100_000}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    assert_eq!(renewed["max_lease_seconds"], 900);
    let (status, error) = post_as(
        &world.app,
        &world.token,
        &lease_path("renew"),
        "renew-zero",
        json!({"lease_epoch": 1, "requested_lease_seconds": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_edit_is_validated_idempotent_and_operator_only(pool: PgPool) {
    let world = world(pool).await;
    let path = format!("/v1/tasks/{}", world.task_id);

    // An agent reads what it is asked to do; it never rewrites it.
    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &path,
        Some(&world.token),
        Some("self"),
        Some(json!({"description": "do less"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");

    for body in [
        json!({}),
        json!({"priority": 101}),
        json!({"title": " "}),
        json!({"description": "x".repeat(65_537)}),
        json!({"status": "ready"}),
    ] {
        let (status, error) = send(
            &world.app,
            Method::PATCH,
            &path,
            None,
            Some("bad"),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    }

    let patch = |key: &'static str, priority: i32| {
        send(
            &world.app,
            Method::PATCH,
            &path,
            None,
            Some(key),
            Some(json!({"description": "The form loses the password.", "priority": priority})),
        )
    };
    let (status, first) = patch("same", 5).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["priority"], 5);
    let (status, replayed) = patch("same", 5).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replayed, first);
    let (status, error) = patch("same", 6).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (status, error) = send(
        &world.app,
        Method::PATCH,
        &path,
        None,
        None,
        Some(json!({"priority": 1})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an edit needs a key: {error}"
    );

    // The agent reads the new text, with the task's history, at its next get.
    let (status, detail) = get_as(&world.app, &world.token, &path).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["description"], "The form loses the password.");
    assert_eq!(detail["history"], json!([]));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_is_created_with_its_description_and_a_bounded_priority(pool: PgPool) {
    let world = world(pool).await;
    let body = |priority: i32| {
        json!({
            "repository_id": world.repository_id, "title": "t", "base_sha": "a".repeat(40),
            "description": "Body", "priority": priority,
        })
    };

    let (status, task) = post(&world.app, "/v1/tasks", Some("described"), body(-100)).await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    assert_eq!(
        (task["description"].as_str(), task["priority"].as_i64()),
        (Some("Body"), Some(-100))
    );
    let (status, error) = post(&world.app, "/v1/tasks", Some("too-low"), body(-101)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn identity_routes_are_forwarded_unchanged(pool: PgPool) {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_string, header, method, path, query_param},
    };

    let identity = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/identity/v1/token"))
        .and(query_param("probe", "1"))
        .and(header("content-type", "application/x-www-form-urlencoded"))
        .and(body_string("grant_type=x"))
        .respond_with(
            ResponseTemplate::new(400)
                .insert_header("cache-control", "no-store")
                .set_body_json(json!({"error": "unsupported_grant_type"})),
        )
        .expect(1)
        .mount(&identity)
        .await;
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let app = crate::routes::router(
        crate::state::AppState::with_policy(
            pool,
            cipher,
            magentos_domain::BaseUrlPolicy::default(),
            crate::routes::test_identity().authenticator(),
            tokio::sync::watch::channel(false).1,
        )
        .with_identity_proxy(url::Url::parse(&identity.uri()).unwrap()),
    );

    let response = tower::ServiceExt::oneshot(
        app,
        axum::http::Request::post("/identity/v1/token?probe=1")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from("grant_type=x"))
            .unwrap(),
    )
    .await
    .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], "unsupported_grant_type");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_administrator_acts_as_themselves(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool.clone());
    let user = Uuid::new_v4();
    let admin = crate::routes::test_identity().admin_token(user);

    let (status, project) = post_as(&app, &admin, "/v1/projects", "p", project_body("app")).await;
    assert_eq!(status, StatusCode::CREATED, "{project}");

    // The change log names the user, not an anonymous operator.
    let (actor_kind, actor): (Option<String>, Option<Uuid>) = sqlx::query_as(
        "SELECT actor_kind, actor::uuid FROM change_log WHERE table_name = 'projects' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((actor_kind.as_deref(), actor), (Some("user"), Some(user)));

    let (status, me) = get_as(&app, &admin, "/v1/me").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        me["principal"],
        json!({"kind": "user", "user_id": user, "admin": true})
    );
    assert!(
        me["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("io.magentos.catalog.manage"))
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_member_only_reads(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (status, _) = post(&app, "/v1/projects", Some("p"), project_body("app")).await;
    assert_eq!(status, StatusCode::CREATED);
    let member = crate::routes::test_identity().user_token(Uuid::new_v4());

    let (status, projects) = get_as(&app, &member, "/v1/projects").await;
    assert_eq!(status, StatusCode::OK, "{projects}");
    assert_eq!(projects["projects"].as_array().unwrap().len(), 1);
    for path in ["/v1/logs", "/v1/dead-letters", "/v1/connections"] {
        let (status, _) = get_as(&app, &member, path).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (status, error) = post_as(&app, &member, "/v1/projects", "q", project_body("x")).await;
    assert_eq!(
        (status, error["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("FORBIDDEN"))
    );

    let (_, me) = get_as(&app, &member, "/v1/me").await;
    let capabilities: Vec<&str> = me["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    // Watching and steering need a role on a project: this member has none.
    assert_eq!(
        capabilities,
        [
            "io.magentos.task.read",
            "io.magentos.change.read",
            "io.magentos.code.read",
            "io.magentos.catalog.read"
        ]
    );

    // A member asks what they may do, but not what someone else may.
    let (status, can) = post_as(
        &app,
        &member,
        "/v1/access/can",
        "ignored",
        json!({"capability": "io.magentos.task.create"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{can}");
    assert_eq!(can["decision"]["allowed"], false);
    let (status, _) = post_as(
        &app,
        &member,
        "/v1/access/can",
        "ignored",
        json!({"capability": "io.magentos.task.create",
               "subject": {"kind": "user", "id": Uuid::new_v4()}}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_registers_its_host_and_the_operator_reads_it(pool: PgPool) {
    let world = world(pool).await;
    let host = format!("/v1/runner-hosts/{}", Uuid::new_v4());
    let body = json!({"name": "build-1", "capacity": {"memory": "16gb"}});

    let (status, error) = send(
        &world.app,
        Method::PUT,
        &host,
        Some(&world.token),
        None,
        Some(body.clone()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an idempotency key is required: {error}"
    );
    let (status, registered) = send(
        &world.app,
        Method::PUT,
        &host,
        Some(&world.token),
        Some("host"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{registered}");
    assert_eq!(registered["owner"]["owner_type"], "organization");
    assert_eq!(registered["agents"].as_array().unwrap().len(), 1);

    let (status, invalid) = send(
        &world.app,
        Method::PUT,
        &host,
        Some(&world.token),
        Some("invalid"),
        Some(json!({"name": "build-1", "hardware": {"GPU": "l4"}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");

    // The operator holds no lease and is no host's agent.
    let (status, _) = send(
        &world.app,
        Method::PUT,
        &host,
        Some(TEST_OPERATOR_TOKEN),
        Some("op"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, listed) = get(&world.app, "/v1/runner-hosts").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["hosts"][0], registered);
    let agent_id = registered["agents"][0].as_str().unwrap();
    let (status, reported) = send(
        &world.app,
        Method::PUT,
        &format!("{host}/availability"),
        Some(&world.token),
        Some("availability"),
        Some(json!({"slots": [{"agent_id": agent_id}], "free_capacity": {"memory": "16gb"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reported}");
    let (_, read) = get(&world.app, &host).await;
    assert_eq!(read["availability"]["free_capacity"]["memory"], "16gb");
    let (status, _) = send(
        &world.app,
        Method::PUT,
        &format!("/v1/runner-hosts/{}/availability", Uuid::new_v4()),
        Some(&world.token),
        Some("elsewhere"),
        Some(json!({"slots": []})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an agent reports only for its own host"
    );
    let (status, _) = get_as(&world.app, &world.token, "/v1/runner-hosts").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "agents do not list hosts");
    let (status, _) = get(&world.app, &format!("/v1/runner-hosts/{}", Uuid::new_v4())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_administrator_sets_a_projects_placement_policy(pool: PgPool) {
    let world = world(pool).await;
    let path = format!("/v1/projects/{}/placement-policy", world.project_id);
    let (status, defaults) = get(&world.app, &path).await;
    assert_eq!(status, StatusCode::OK, "{defaults}");
    assert_eq!(defaults["version"], 0);
    assert_eq!(defaults["policy"]["strategy"], "balanced");

    let policy = json!({"strategy": "pack", "rules": [
        {"effect": "prefer", "weight": 2, "when": {"min_priority": 50}, "slot": {"idle": true}}
    ]});
    let (status, set) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("policy-1"),
        Some(policy.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["version"], 1);
    let (_, again) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("policy-2"),
        Some(policy.clone()),
    )
    .await;
    assert_eq!(again["version"], 1, "the same policy adds no version");

    let (status, invalid) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("policy-3"),
        Some(json!({"exploration": 2})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    let (status, _) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(&world.token),
        Some("policy-4"),
        Some(policy),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "agents do not set policies");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_simulation_places_the_ready_task_and_writes_nothing(pool: PgPool) {
    let world = world(pool).await;
    let path = format!("/v1/projects/{}/placement/simulate", world.project_id);
    let (status, plan) = send(
        &world.app,
        Method::POST,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        None,
        Some(json!({"policy": {"strategy": "spread"}, "seed": 7})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["policy_version"], Value::Null, "a trial policy");
    assert_eq!(plan["placements"][0]["task_id"], world.task_id);
    assert_eq!(plan["estimated"], false, "no analytics here");
    let reserved: i64 = sqlx::query_scalar("SELECT count(*) FROM task_reservations")
        .fetch_one(&world.pool)
        .await
        .unwrap();
    assert_eq!(reserved, 0);

    let (status, _) = send(
        &world.app,
        Method::POST,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        None,
        Some(json!({"policy": {"exploration": 3}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &world.app,
        Method::POST,
        &path,
        Some(&world.token),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_administrator_sets_validates_and_simulates_guardrails(pool: PgPool) {
    let world = world(pool).await;
    let path = format!("/v1/guardrails/project/{}", world.project_id);
    let (status, empty) = get(&world.app, &path).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["version"], 0);

    let document = json!({"guardrails": [{
        "name": "protect-infra",
        "moments": ["propose"],
        "when": {"type": "all", "of": [
            {"type": "path_matches", "pattern": "infra/**"},
            {"type": "actor_kind", "is": "agent"}
        ]},
        "then": {"type": "deny"}
    }]});
    let (status, set) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("guardrails-1"),
        Some(document.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["version"], 1);
    let (_, again) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("guardrails-2"),
        Some(document),
    )
    .await;
    assert_eq!(again["version"], 1, "the same document adds no version");

    let (status, invalid) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(TEST_OPERATOR_TOKEN),
        Some("guardrails-3"),
        Some(json!({"guardrails": [{"name": "x", "moments": [], "when": {"type": "actor_kind", "is": "agent"}, "then": {"type": "warn"}}]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");

    // A document in YAML is read, and a bad one is an answer, not an error.
    let (status, checked) = send(
        &world.app,
        Method::POST,
        "/v1/guardrails/validate",
        Some(TEST_OPERATOR_TOKEN),
        Some("guardrails-4"),
        Some(json!({"document": "guardrails: [{name: a, moments: [propose], when: {type: path_matches, pattern: '**'}, then: {type: warn}}]"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert_eq!(checked["valid"], true);
    assert_eq!(checked["warnings"][0]["message"], "matches everything");
    let (_, bad) = send(
        &world.app,
        Method::POST,
        "/v1/guardrails/validate",
        Some(TEST_OPERATOR_TOKEN),
        Some("guardrails-5"),
        Some(json!({"document": "guardrails: 3"})),
    )
    .await;
    assert_eq!(bad["valid"], false);

    let (status, decision) = send(
        &world.app,
        Method::POST,
        "/v1/guardrails/simulate",
        Some(TEST_OPERATOR_TOKEN),
        Some("guardrails-6"),
        Some(json!({
            "scope": "project", "scope_id": world.project_id, "moment": "propose",
            "target_ref": "refs/heads/main", "paths": ["infra/main.tf"], "actor": "agent"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{decision}");
    assert_eq!(decision["verdict"]["type"], "deny");
    assert_eq!(decision["rules"][0]["nodes"][0]["result"], "matched");

    let (status, _) = send(
        &world.app,
        Method::PUT,
        &path,
        Some(&world.token),
        Some("guardrails-7"),
        Some(json!({"guardrails": []})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "agents do not set guardrails"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn skills_are_drafts_until_an_operator_approves_and_assigns_them(pool: PgPool) {
    let world = world(pool).await;
    let organization = "00000000-0000-0000-0000-000000000000";
    let body = "---\nname: review\ndescription: How to review.\n---\n# Review\nRun the tests.\n";
    let (status, created) = send(
        &world.app,
        Method::POST,
        &format!("/v1/organizations/{organization}/skills"),
        Some(TEST_OPERATOR_TOKEN),
        Some("skill-1"),
        Some(json!({"name": "review", "body": body})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["status"], "draft");
    let id = created["id"].as_str().unwrap().to_owned();

    // A skill with a secret in it cannot be approved.
    let (_, leaky) = send(
        &world.app,
        Method::POST,
        &format!("/v1/organizations/{organization}/skills"),
        Some(TEST_OPERATOR_TOKEN),
        Some("skill-2"),
        Some(json!({"name": "leaky", "body": "---\nname: leaky\ndescription: x\n---\nAKIAABCDEFGHIJKLMNOP\n"})),
    )
    .await;
    let (status, refused) = send(
        &world.app,
        Method::POST,
        &format!("/v1/skills/{}/approve", leaky["id"].as_str().unwrap()),
        Some(TEST_OPERATOR_TOKEN),
        Some("skill-3"),
        Some(json!({"content_hash": leaky["content_hash"]})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    // The agent receives nothing while it is a draft, and the skill once it
    // is approved and assigned to the agent's project.
    let (_, claim) = world.claim_as(&world.token, "claim-1").await;
    let skills_path = format!(
        "/v1/tasks/{}/skills?lease_epoch={}",
        world.task_id, claim["lease_epoch"]
    );
    let (status, none) = send(
        &world.app,
        Method::GET,
        &skills_path,
        Some(&world.token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{none}");
    assert_eq!(none["skills"].as_array().unwrap().len(), 0);

    let (status, approved) = send(
        &world.app,
        Method::POST,
        &format!("/v1/skills/{id}/approve"),
        Some(TEST_OPERATOR_TOKEN),
        Some("skill-4"),
        Some(json!({"content_hash": created["content_hash"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let (status, assigned) = send(
        &world.app,
        Method::POST,
        &format!("/v1/skills/{id}/assignments"),
        Some(TEST_OPERATOR_TOKEN),
        Some("skill-5"),
        Some(json!({"scope": "project", "scope_id": world.project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{assigned}");
    let (_, received) = send(
        &world.app,
        Method::GET,
        &skills_path,
        Some(&world.token),
        None,
        None,
    )
    .await;
    assert_eq!(received["skills"][0]["name"], "review");
    assert_eq!(received["skills"][0]["body"], body);

    // Agents manage nothing.
    let (status, _) = send(
        &world.app,
        Method::POST,
        &format!("/v1/skills/{id}/approve"),
        Some(&world.token),
        Some("skill-6"),
        Some(json!({"content_hash": created["content_hash"]})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn instructions_reach_the_lease_holder_and_a_locked_name_stays_put(pool: PgPool) {
    let world = world(pool).await;
    let organization = "00000000-0000-0000-0000-000000000000";
    let operator = |method, path: String, key: &'static str, body| {
        let app = world.app.clone();
        async move {
            send(
                &app,
                method,
                &path,
                Some(TEST_OPERATOR_TOKEN),
                Some(key),
                body,
            )
            .await
        }
    };
    let create = |key, body: &'static str| {
        operator(
            Method::POST,
            format!("/v1/organizations/{organization}/instructions"),
            key,
            Some(json!({"name": "security", "description": "", "body": body})),
        )
    };
    let (status, created) = create("instruction-1", "Never push secrets.").await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["status"], "draft");
    let id = created["id"].as_str().unwrap().to_owned();
    let (status, _) = operator(
        Method::POST,
        format!("/v1/instructions/{id}/approve"),
        "instruction-2",
        Some(json!({"content_hash": created["content_hash"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, assigned) = operator(
        Method::POST,
        format!("/v1/instructions/{id}/assignments"),
        "instruction-3",
        Some(json!({"scope": "organization", "scope_id": organization, "locked": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{assigned}");

    // A lower block of the locked name is refused with its own code.
    let (_, lower) = create("instruction-4", "Push what you like.").await;
    let (status, refused) = operator(
        Method::POST,
        format!(
            "/v1/instructions/{}/assignments",
            lower["id"].as_str().unwrap()
        ),
        "instruction-5",
        Some(json!({"scope": "project", "scope_id": world.project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "INSTRUCTION_LOCKED");
    // Locking outside the organisation is a validation failure.
    let (status, _) = operator(
        Method::POST,
        format!(
            "/v1/instructions/{}/assignments",
            lower["id"].as_str().unwrap()
        ),
        "instruction-6",
        Some(json!({"scope": "project", "scope_id": world.project_id, "locked": true})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The view of the project names the block and where it comes from.
    let (status, view) = operator(
        Method::GET,
        format!(
            "/v1/instructions/effective?scope=project&scope_id={}",
            world.project_id
        ),
        "unused",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["entries"][0]["origin"], "inherited");
    assert_eq!(view["entries"][0]["locked"], true);

    // The agent holding the lease receives it, and nobody else reads it.
    let (_, claim) = world.claim_as(&world.token, "claim-1").await;
    let path = format!(
        "/v1/tasks/{}/instructions?lease_epoch={}",
        world.task_id, claim["lease_epoch"]
    );
    let (status, received) = send(
        &world.app,
        Method::GET,
        &path,
        Some(&world.token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{received}");
    assert_eq!(received["instructions"][0]["name"], "security");
    assert_eq!(received["instructions"][0]["body"], "Never push secrets.");
    let stale = format!(
        "/v1/tasks/{}/instructions?lease_epoch={}",
        world.task_id,
        claim["lease_epoch"].as_i64().unwrap() + 1
    );
    let (status, _) = send(
        &world.app,
        Method::GET,
        &stale,
        Some(&world.token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Agents manage nothing.
    let (status, _) = send(
        &world.app,
        Method::POST,
        &format!("/v1/organizations/{organization}/instructions"),
        Some(&world.token),
        Some("instruction-7"),
        Some(json!({"name": "mine", "body": "x"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// A connected client (an MCP client signed in through the browser) holds the
/// token of an agent, limited to what the MCP tools call.
#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_connected_clients_token_reaches_only_the_mcp_tools(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let (project_id, _, _) = seed_repository(&app).await;
    let (agent_id, key) = agent_token(&app, &project_id, "delegated").await;
    let token = test_identity().delegated_agent_token(
        Uuid::parse_str(&agent_id).unwrap(),
        magentos_contracts::ProjectId(Uuid::parse_str(&project_id).unwrap()),
        Uuid::new_v4(),
    );

    // The tools' routes work, as the agent.
    let (status, body) = get_as(&app, &token, "/v1/tasks").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = get_as(&app, &token, "/v1/changes").await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{body}");

    // Everything else an agent's own token reaches is refused to it.
    for path in ["/v1/me", "/v1/limits", "/v1/agents/me/signals"] {
        let (status, body) = get_as(&app, &token, path).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        let (status, body) = get_as(&app, &key, path).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "the agent's own key: {path}: {body}"
        );
    }
}
