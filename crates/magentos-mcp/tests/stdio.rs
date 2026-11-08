//! Two `magentos-mcp` processes, each with its own agent token, driven over
//! stdio against the real API running in-process on a random port.
//!
//! Requires `DATABASE_URL` (see `docs/LOCAL_DEVELOPMENT.md`); each test runs in
//! its own freshly migrated database. The Git host is a mock server.

use std::{process::Stdio, sync::Arc, time::Duration};

use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

const OPERATOR_TOKEN: &str = "mcp-test-operator-token-0123456789abcdef";
/// Base64 of 32 zero bytes: a throwaway root key for tests only.
const ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RESULT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BRANCH: &str = "magentos/task-1";
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The API on a random local port, one project with a repository on a mock
/// GitHub, one ready task, and two agents of that project.
struct World {
    api: String,
    http: reqwest::Client,
    git_host: MockServer,
    task_id: String,
    token_a: String,
    token_b: String,
}

impl World {
    async fn new(pool: PgPool) -> Self {
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'mcp-test')")
            .bind(Uuid::nil())
            .execute(&pool)
            .await
            .unwrap();
        let cipher = SecretCipher::from_base64(ROOT_KEY, "test".to_owned()).unwrap();
        let policy = BaseUrlPolicy {
            allow_private_hosts: true,
        };
        let app = magentos_api::app(pool, cipher, policy, OPERATOR_TOKEN);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut world = Self {
            api,
            http: reqwest::Client::new(),
            git_host: MockServer::start().await,
            task_id: String::new(),
            token_a: String::new(),
            token_b: String::new(),
        };
        let project = world
            .operator(
                "/v1/projects",
                json!({"name": "mcp", "owner": {"owner_type": "organization", "owner_id": Uuid::nil()}}),
            )
            .await;
        let connection = world
            .operator(
                "/v1/connections",
                json!({
                    "name": "fake-github",
                    "owner": {"owner_type": "organization", "owner_id": Uuid::nil()},
                    "provider": "github",
                    "auth_method": "personal_access_token",
                    "provider_config": {"base_url": world.git_host.uri()},
                    "credential": "ghp_test_token",
                }),
            )
            .await;
        let repository = world
            .operator(
                "/v1/repositories",
                json!({
                    "project_id": project["id"],
                    "name": "app",
                    "git_remote_url": "https://github.com/acme/app.git",
                    "default_ref": null,
                    "connection_id": connection["id"],
                }),
            )
            .await;
        let task = world
            .operator(
                "/v1/tasks",
                json!({"repository_id": repository["id"], "title": "t", "base_sha": BASE_SHA}),
            )
            .await;
        world.task_id = task["id"].as_str().unwrap().to_owned();
        let project_id = project["id"].as_str().unwrap();
        world.token_a = world.agent_token(project_id, "agent-a").await;
        world.token_b = world.agent_token(project_id, "agent-b").await;
        world
    }

    /// An operator `POST` that must succeed; returns the response body.
    async fn operator(&self, route: &str, body: Value) -> Value {
        let response = self
            .http
            .post(format!("{}{route}", self.api))
            .bearer_auth(OPERATOR_TOKEN)
            .header("Idempotency-Key", Uuid::new_v4().to_string())
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert!(status.is_success(), "{route}: {status} {body}");
        body
    }

    async fn agent_token(&self, project_id: &str, name: &str) -> String {
        let agent = self
            .operator(
                &format!("/v1/projects/{project_id}/agents"),
                json!({"name": name}),
            )
            .await;
        let issued = self
            .operator(
                &format!("/v1/agents/{}/tokens", agent["id"].as_str().unwrap()),
                json!({}),
            )
            .await;
        issued["token"].as_str().unwrap().to_owned()
    }

    async fn agent(&self, token: &str) -> Agent {
        Agent::start(&self.api, token).await
    }

    /// Makes the mock GitHub report `BRANCH` at `RESULT_SHA`, ahead of the base.
    async fn host_reports_the_result(&self) {
        Mock::given(method("GET"))
            .and(path(format!("/repos/acme/app/git/ref/heads/{BRANCH}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ref": format!("refs/heads/{BRANCH}"),
                "object": {"sha": RESULT_SHA, "type": "commit"},
            })))
            .mount(&self.git_host)
            .await;
        Mock::given(method("GET"))
            .and(path(format!(
                "/repos/acme/app/compare/{BASE_SHA}...{RESULT_SHA}"
            )))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"status": "ahead", "ahead_by": 1, "behind_by": 0})),
            )
            .mount(&self.git_host)
            .await;
    }
}

/// What a tool call returned: whether it is an error, and its structured content.
#[derive(Debug)]
struct Outcome {
    is_error: bool,
    value: Value,
}

impl Outcome {
    #[track_caller]
    fn ok(self) -> Value {
        assert!(!self.is_error, "expected success, got {}", self.value);
        self.value
    }

    #[track_caller]
    fn code(&self) -> &str {
        assert!(self.is_error, "expected an error, got {}", self.value);
        self.value["code"].as_str().unwrap()
    }
}

/// One `magentos-mcp` process and the JSON-RPC session over its stdio.
struct Agent {
    _child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
    stderr: Arc<Mutex<String>>,
    next_id: i64,
}

impl Agent {
    async fn start(api: &str, token: &str) -> Self {
        // `sqlx::test` loads the repository's `.env` into this process; the
        // server must run with its own default log filter, not a developer's.
        let mut child = Command::new(env!("CARGO_BIN_EXE_magentos-mcp"))
            .env("MAGENTOS_API_URL", api)
            .env("MAGENTOS_TOKEN", token)
            .env_remove("RUST_LOG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        // Drain standard error so a chatty server can never block on it.
        let stderr = Arc::new(Mutex::new(String::new()));
        let mut pipe = child.stderr.take().unwrap();
        let sink = Arc::clone(&stderr);
        tokio::spawn(async move {
            let mut buffer = String::new();
            let _ = pipe.read_to_string(&mut buffer).await;
            sink.lock().await.push_str(&buffer);
        });
        let mut agent = Self {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()).lines(),
            _child: child,
            stderr,
            next_id: 0,
        };
        let init = agent
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "stdio-test", "version": "0"},
                }),
            )
            .await;
        assert_eq!(init["result"]["serverInfo"]["name"], "magentos", "{init}");
        agent
            .send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        agent
    }

    async fn send(&mut self, message: &Value) {
        let mut line = message.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    /// Sends a request and returns its response. Every line the server writes
    /// on the way must be a JSON-RPC 2.0 message.
    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        loop {
            let line = tokio::time::timeout(READ_TIMEOUT, self.stdout.next_line())
                .await
                .expect("the server answers in time")
                .unwrap()
                .expect("the server keeps stdout open");
            let message: Value = serde_json::from_str(&line)
                .unwrap_or_else(|_| panic!("stdout carried a non-JSON line: {line:?}"));
            assert_eq!(message["jsonrpc"], "2.0", "{line}");
            if message["id"] == id {
                return message;
            }
        }
    }

    async fn call(&mut self, tool: &str, arguments: Value) -> Outcome {
        let response = self
            .request("tools/call", json!({"name": tool, "arguments": arguments}))
            .await;
        let result = &response["result"];
        assert!(result.is_object(), "{tool}: {response}");
        Outcome {
            is_error: result["isError"] == true,
            value: result["structuredContent"].clone(),
        }
    }

    async fn stderr(&self) -> String {
        self.stderr.lock().await.clone()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_tool_list_is_exactly_the_eight_agent_tools(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let listed = agent.request("tools/list", json!({})).await;

    let mut names: Vec<_> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "change_get",
            "change_list",
            "change_propose",
            "task_claim",
            "task_get",
            "task_list",
            "task_release",
            "task_renew",
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn claim_renew_and_release_succeed(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();

    let listed = agent
        .call("task_list", json!({"status": "ready"}))
        .await
        .ok();
    assert_eq!(listed["tasks"][0]["id"], task);
    let lease = agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    assert_eq!(lease["lease_epoch"], 1);
    assert_eq!(lease["status"], "claimed");
    assert!(
        lease["idempotency_key"]
            .as_str()
            .unwrap()
            .starts_with("mcp-task_claim-")
    );
    let renewed = agent
        .call("task_renew", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();
    assert_eq!(renewed["lease_epoch"], 1);
    let released = agent
        .call("task_release", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();
    assert_eq!(released["status"], "ready");

    let detail = agent.call("task_get", json!({"task_id": task})).await.ok();
    assert_eq!(detail["status"], "ready");
    assert!(!agent.stderr().await.contains(&world.token_a));
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_agents_racing_to_claim_yield_exactly_one_lease(pool: PgPool) {
    let world = World::new(pool).await;
    let mut a = world.agent(&world.token_a).await;
    let mut b = world.agent(&world.token_b).await;
    let claim = json!({"task_id": world.task_id});

    let (first, second) = tokio::join!(
        a.call("task_claim", claim.clone()),
        b.call("task_claim", claim)
    );

    let outcomes = [first, second];
    let winners = outcomes.iter().filter(|outcome| !outcome.is_error).count();
    assert_eq!(winners, 1, "{outcomes:?}");
    let loser = outcomes.iter().find(|outcome| outcome.is_error).unwrap();
    assert_eq!(loser.code(), "CONFLICT", "{loser:?}");
    assert_eq!(loser.value["http_status"], 409);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_superseded_epoch_is_refused_as_stale(pool: PgPool) {
    let world = World::new(pool).await;
    let mut a = world.agent(&world.token_a).await;
    let mut b = world.agent(&world.token_b).await;
    let task = world.task_id.as_str();
    a.call("task_claim", json!({"task_id": task})).await.ok();
    a.call("task_release", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();
    let lease = b.call("task_claim", json!({"task_id": task})).await.ok();
    assert_eq!(lease["lease_epoch"], 2);

    let stale = a
        .call("task_renew", json!({"task_id": task, "lease_epoch": 1}))
        .await;

    assert_eq!(stale.code(), "STALE_LEASE");
    assert_eq!(stale.value["retryable"], false);
    assert!(
        stale.value["idempotency_key"].is_string(),
        "a failed mutation reports its key"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lost_answer_retried_with_its_key_returns_the_same_lease(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();

    let first = agent
        .call(
            "task_claim",
            json!({"task_id": task, "idempotency_key": "claim-1"}),
        )
        .await
        .ok();
    let retried = agent
        .call(
            "task_claim",
            json!({"task_id": task, "idempotency_key": "claim-1"}),
        )
        .await
        .ok();

    assert_eq!(retried, first);
    assert_eq!(retried["idempotency_key"], "claim-1");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_fresh_key_after_release_claims_anew_instead_of_replaying(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    let first = agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    agent
        .call("task_release", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();

    let second = agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();

    assert_eq!(second["lease_epoch"], 2);
    assert_ne!(second["idempotency_key"], first["idempotency_key"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn change_list_finds_the_change_after_a_lost_proposal(pool: PgPool) {
    let world = World::new(pool).await;
    world.host_reports_the_result().await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    let proposal = json!({
        "task_id": task,
        "lease_epoch": 1,
        "result_sha": RESULT_SHA,
        "branch": BRANCH,
    });
    let change = agent.call("change_propose", proposal.clone()).await.ok();
    assert_eq!(change["status"], "proposed");

    // The agent never saw that answer and wrongly retries under a new key.
    let retried = agent.call("change_propose", proposal).await;
    assert_eq!(retried.code(), "CONFLICT");

    let listed = agent
        .call("change_list", json!({"task_id": task}))
        .await
        .ok();
    let changes = listed["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["id"], change["id"]);
    assert_eq!(changes[0]["result_sha"], RESULT_SHA);
    let read = agent
        .call("change_get", json!({"change_id": change["id"]}))
        .await
        .ok();
    assert_eq!(read, changes[0]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn bad_arguments_are_validation_failures_without_calling_the_api(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();

    for (tool, arguments) in [
        ("task_get", json!({"task_id": "not-a-uuid"})),
        ("task_get", json!({})),
        (
            "task_claim",
            json!({"task_id": task, "token": world.token_b}),
        ),
        ("task_renew", json!({"task_id": task})),
        ("task_list", json!({"url": "http://elsewhere"})),
    ] {
        let outcome = agent.call(tool, arguments.clone()).await;
        assert_eq!(outcome.code(), "VALIDATION_FAILED", "{tool} {arguments}");
        assert_eq!(outcome.value["http_status"], Value::Null, "{tool}");
    }
    let detail = agent.call("task_get", json!({"task_id": task})).await.ok();
    assert_eq!(
        detail["status"], "ready",
        "the smuggled token claimed nothing"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn api_errors_keep_their_code(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let missing = agent
        .call("task_get", json!({"task_id": Uuid::new_v4()}))
        .await;
    assert_eq!(missing.code(), "NOT_FOUND");
    assert_eq!(missing.value["http_status"], 404);

    let unproposable = agent
        .call(
            "change_propose",
            json!({"task_id": world.task_id, "lease_epoch": 1, "result_sha": "xyz", "branch": BRANCH}),
        )
        .await;
    assert_eq!(unproposable.code(), "VALIDATION_FAILED");
    assert_eq!(unproposable.value["http_status"], 400);

    let mut revoked = world.agent("mag_not_a_real_token").await;
    let refused = revoked.call("task_list", json!({})).await;
    assert_eq!(refused.code(), "UNAUTHENTICATED");
    assert_eq!(refused.value["http_status"], 401);
}

#[tokio::test]
async fn the_server_refuses_to_start_with_the_operator_token() {
    let output = Command::new(env!("CARGO_BIN_EXE_magentos-mcp"))
        .env("MAGENTOS_API_URL", "http://127.0.0.1:9")
        .env("MAGENTOS_TOKEN", OPERATOR_TOKEN)
        .env_remove("RUST_LOG")
        .stdin(Stdio::null())
        .output()
        .await
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "nothing but protocol on stdout");
    assert!(stderr.contains("agent token"), "{stderr}");
    assert!(!stderr.contains(OPERATOR_TOKEN), "{stderr}");
}
