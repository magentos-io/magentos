//! The MCP scenarios shared by both transports. `tests/stdio.rs` runs them
//! against one `magentos-mcp` process per agent, `tests/http.rs` against one
//! HTTP server shared by every agent; each names its transport as
//! `crate::TRANSPORT`. The real API runs in-process on a random port.
//!
//! Requires `DATABASE_URL` (see `docs/LOCAL_DEVELOPMENT.md`); each test runs in
//! its own freshly migrated database. The Git host is a mock server.

#![allow(
    dead_code,
    reason = "each test binary uses the part of the harness for its transport"
)]

use std::{process::Stdio, sync::Arc, time::Duration};

use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{Mutex, OnceCell},
};
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

/// How the agents under test reach the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// One server process per agent, speaking JSON-RPC over its stdio.
    Stdio,
    /// One server process for every agent, each request carrying its own token.
    Http,
}

pub const OPERATOR_TOKEN: &str = "mcp-test-operator-token-0123456789abcdef";
/// Base64 of 32 zero bytes: a throwaway root key for tests only.
const ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const RESULT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const BRANCH: &str = "magentos/task-1";
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The API on a random local port, one project with a repository on a mock
/// GitHub, one ready task, and two agents of that project.
pub struct World {
    pub pool: PgPool,
    pub api: String,
    http: reqwest::Client,
    git_host: MockServer,
    pub task_id: String,
    repository_id: String,
    pub agent_a: String,
    pub token_a: String,
    pub agent_b: String,
    pub token_b: String,
    /// The one HTTP server every agent of this world shares, started on first use.
    http_server: OnceCell<HttpServer>,
    /// Stands in for the identity service, which issues and exchanges keys.
    identity: std::sync::Arc<magentos_auth_token::testing::TestIssuer>,
}

impl World {
    pub async fn new(pool: PgPool) -> Self {
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'mcp-test')")
            .bind(Uuid::nil())
            .execute(&pool)
            .await
            .unwrap();
        let cipher = SecretCipher::from_base64(ROOT_KEY, "test".to_owned()).unwrap();
        let policy = BaseUrlPolicy {
            allow_private_hosts: true,
        };
        let identity = magentos_auth_token::testing::TestIssuer::new();
        identity.accept_operator_credential(OPERATOR_TOKEN);
        let app = magentos_api::app(pool.clone(), cipher, policy, identity.authenticator());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut world = Self {
            pool,
            api,
            http: reqwest::Client::new(),
            git_host: MockServer::start().await,
            task_id: String::new(),
            repository_id: String::new(),
            agent_a: String::new(),
            token_a: String::new(),
            agent_b: String::new(),
            token_b: String::new(),
            http_server: OnceCell::new(),
            identity,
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
        world.repository_id = repository["id"].as_str().unwrap().to_owned();
        let project_id = project["id"].as_str().unwrap();
        (world.agent_a, world.token_a) = world.agent_token(project_id, "agent-a").await;
        (world.agent_b, world.token_b) = world.agent_token(project_id, "agent-b").await;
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

    /// Another ready task in the world's repository; returns its ID.
    async fn add_task(&self, title: &str) -> String {
        let task = self
            .operator(
                "/v1/tasks",
                json!({"repository_id": self.repository_id, "title": title, "base_sha": BASE_SHA}),
            )
            .await;
        task["id"].as_str().unwrap().to_owned()
    }

    /// A new agent of the project: its ID and a key the identity service
    /// exchanges for its access tokens.
    async fn agent_token(&self, project_id: &str, name: &str) -> (String, String) {
        let agent = self
            .operator(
                &format!("/v1/projects/{project_id}/agents"),
                json!({"name": name}),
            )
            .await;
        let agent_id = agent["id"].as_str().unwrap().to_owned();
        let key = format!("mag_{}", Uuid::new_v4().simple());
        self.identity.accept_agent_credential(
            &key,
            Uuid::parse_str(&agent_id).unwrap(),
            magentos_contracts::ProjectId(Uuid::parse_str(project_id).unwrap()),
        );
        (agent_id, key)
    }

    /// An agent session on the transport under test.
    pub async fn agent(&self, token: &str) -> Agent {
        match crate::TRANSPORT {
            Transport::Stdio => Agent::start_stdio(&self.api, token).await,
            Transport::Http => {
                let server = self
                    .http_server
                    .get_or_init(|| HttpServer::start(&self.api))
                    .await;
                Agent::start_http(server, token).await
            }
        }
    }

    /// The shared HTTP server, for tests that talk to it directly.
    pub async fn http_server(&self) -> &HttpServer {
        self.http_server
            .get_or_init(|| HttpServer::start(&self.api))
            .await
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
pub struct Outcome {
    pub is_error: bool,
    pub value: Value,
}

impl Outcome {
    #[track_caller]
    pub fn ok(self) -> Value {
        assert!(!self.is_error, "expected success, got {}", self.value);
        self.value
    }

    #[track_caller]
    pub fn code(&self) -> &str {
        assert!(self.is_error, "expected an error, got {}", self.value);
        self.value["code"].as_str().unwrap()
    }
}

/// Starts `command` with its standard error collected as it arrives, so a
/// chatty server can never block on a full pipe and a test can read the log.
fn spawn(command: &mut Command) -> (Child, Arc<Mutex<String>>) {
    // `sqlx::test` loads the repository's `.env` into this process; the
    // server must run with its own default log filter, not a developer's.
    let mut child = command
        .env_remove("RUST_LOG")
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stderr = Arc::new(Mutex::new(String::new()));
    let mut pipe = child.stderr.take().unwrap();
    let sink = Arc::clone(&stderr);
    tokio::spawn(async move {
        let mut chunk = [0_u8; 4096];
        while let Ok(read) = pipe.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            sink.lock()
                .await
                .push_str(&String::from_utf8_lossy(&chunk[..read]));
        }
    });
    (child, stderr)
}

/// One `magentos-mcp --transport http` process, serving every agent of a world.
pub struct HttpServer {
    _child: Child,
    /// The MCP endpoint, such as `http://127.0.0.1:41234/mcp`.
    pub url: String,
    /// Everything the server has logged so far.
    pub stderr: Arc<Mutex<String>>,
}

impl HttpServer {
    pub async fn start(api: &str) -> Self {
        let (child, stderr) = spawn(
            Command::new(env!("CARGO_BIN_EXE_magentos-mcp"))
                .args(["--transport", "http", "--listen", "127.0.0.1:0"])
                .env("MAGENTOS_API_URL", api)
                // The server must not take an identity from its environment.
                .env_remove("MAGENTOS_TOKEN")
                .stdin(Stdio::null()),
        );
        let started = tokio::time::Instant::now();
        let url = loop {
            let log = stderr.lock().await.clone();
            if let Some(address) = log
                .split("listening on ")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
            {
                break format!("http://{address}");
            }
            assert!(
                started.elapsed() < READ_TIMEOUT,
                "the server never listened: {log}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        Self {
            _child: child,
            url,
            stderr,
        }
    }

    /// The server's log so far.
    pub async fn log(&self) -> String {
        self.stderr.lock().await.clone()
    }
}

/// How an agent session talks to its server.
enum Wire {
    Stdio {
        _child: Box<Child>,
        stdin: ChildStdin,
        stdout: Lines<BufReader<ChildStdout>>,
    },
    Http {
        client: reqwest::Client,
        url: String,
        token: String,
    },
}

/// One agent's MCP session on the transport under test.
pub struct Agent {
    /// What the server said about itself when the session opened.
    pub instructions: String,
    wire: Wire,
    stderr: Arc<Mutex<String>>,
    next_id: i64,
}

impl Agent {
    async fn start_stdio(api: &str, token: &str) -> Self {
        let (mut child, stderr) = spawn(
            Command::new(env!("CARGO_BIN_EXE_magentos-mcp"))
                .env("MAGENTOS_API_URL", api)
                .env("MAGENTOS_TOKEN", token)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped()),
        );
        let wire = Wire::Stdio {
            stdin: child.stdin.take().unwrap(),
            stdout: BufReader::new(child.stdout.take().unwrap()).lines(),
            _child: Box::new(child),
        };
        Self::open(wire, stderr).await
    }

    async fn start_http(server: &HttpServer, token: &str) -> Self {
        let wire = Wire::Http {
            client: reqwest::Client::new(),
            url: server.url.clone(),
            token: token.to_owned(),
        };
        Self::open(wire, Arc::clone(&server.stderr)).await
    }

    /// Opens the session: the `initialize` handshake.
    async fn open(wire: Wire, stderr: Arc<Mutex<String>>) -> Self {
        let mut agent = Self {
            instructions: String::new(),
            wire,
            stderr,
            next_id: 0,
        };
        let init = agent
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "suite-test", "version": "0"},
                }),
            )
            .await;
        assert_eq!(init["result"]["serverInfo"]["name"], "magentos", "{init}");
        agent.instructions = init["result"]["instructions"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        agent
            .send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        agent
    }

    /// Sends a message that expects no response.
    async fn send(&mut self, message: &Value) {
        match &mut self.wire {
            Wire::Stdio { stdin, .. } => {
                let mut line = message.to_string();
                line.push('\n');
                stdin.write_all(line.as_bytes()).await.unwrap();
                stdin.flush().await.unwrap();
            }
            Wire::Http { client, url, token } => {
                let response = post(client, url, token, message).await;
                assert!(
                    response.status().is_success(),
                    "{message}: {}",
                    response.status()
                );
            }
        }
    }

    /// Sends a request and returns its response. Every message the server
    /// writes on the way must be a JSON-RPC 2.0 message.
    pub async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        match &mut self.wire {
            Wire::Stdio { stdin, stdout, .. } => {
                let mut line = request.to_string();
                line.push('\n');
                stdin.write_all(line.as_bytes()).await.unwrap();
                stdin.flush().await.unwrap();
                loop {
                    let line = tokio::time::timeout(READ_TIMEOUT, stdout.next_line())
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
            Wire::Http { client, url, token } => {
                let response = post(client, url, token, &request).await;
                assert_eq!(response.status(), 200, "{request}");
                read_response(response, id).await
            }
        }
    }

    pub async fn call(&mut self, tool: &str, arguments: Value) -> Outcome {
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

    pub async fn stderr(&self) -> String {
        self.stderr.lock().await.clone()
    }
}

/// `POST`s one JSON-RPC message to the HTTP endpoint under an agent token.
pub async fn post(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    message: &Value,
) -> reqwest::Response {
    client
        .post(url)
        .bearer_auth(token)
        .header("Accept", "application/json, text/event-stream")
        .json(message)
        .timeout(READ_TIMEOUT)
        .send()
        .await
        .unwrap()
}

/// The JSON-RPC response with `id`, from a JSON body or an event stream.
async fn read_response(response: reqwest::Response, id: i64) -> Value {
    let streamed = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let body = response.text().await.unwrap();
    let messages: Vec<Value> = if streamed {
        body.lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .filter(|data| !data.trim().is_empty())
            .map(|data| serde_json::from_str(data.trim()).unwrap())
            .collect()
    } else {
        vec![serde_json::from_str(&body).unwrap_or_else(|_| panic!("not JSON: {body:?}"))]
    };
    for message in &messages {
        assert_eq!(message["jsonrpc"], "2.0", "{message}");
    }
    messages
        .into_iter()
        .find(|message| message["id"] == id)
        .unwrap_or_else(|| panic!("no response to request {id}: {body:?}"))
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_tool_list_is_exactly_the_thirteen_agent_tools(pool: PgPool) {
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
            "capability_request",
            "change_get",
            "change_list",
            "change_propose",
            "limits_get",
            "task_claim",
            "task_get",
            "task_list",
            "task_next",
            "task_release",
            "task_renew",
            "task_split",
            "verification_submit",
        ]
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn task_next_claims_a_task_then_says_to_wait_on_an_empty_queue(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let claimed = agent.call("task_next", json!({})).await.ok();
    assert_eq!(
        claimed["claimed"]["lease"]["task_id"],
        world.task_id.as_str()
    );
    assert_eq!(claimed["claimed"]["task"]["id"], world.task_id.as_str());
    assert_eq!(claimed["next"]["tool"], "task_renew");
    assert_eq!(
        claimed["next"]["arguments"]["lease_epoch"],
        claimed["claimed"]["lease"]["lease_epoch"]
    );

    let empty = agent.call("task_next", json!({})).await.ok();
    assert_eq!(empty["claimed"], Value::Null);
    assert_eq!(empty["next"]["tool"], "task_next");
    assert!(empty["next"]["after_seconds"].as_u64().unwrap() > 0);
    assert!(empty["idempotency_key"].is_string());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn two_agents_racing_on_task_next_get_different_tasks(pool: PgPool) {
    let world = World::new(pool).await;
    let second = world.add_task("second").await;
    let (mut a, mut b) = (
        world.agent(&world.token_a).await,
        world.agent(&world.token_b).await,
    );

    let (first, other) = tokio::join!(
        a.call("task_next", json!({})),
        b.call("task_next", json!({}))
    );
    let mut claimed = [first.ok(), other.ok()].map(|outcome| {
        outcome["claimed"]["lease"]["task_id"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    claimed.sort();

    let mut expected = [world.task_id.clone(), second];
    expected.sort();
    assert_eq!(claimed, expected);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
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

// Conformance transcripts: the mistakes a weaker tool-caller is expected to
// make, scripted as MCP sessions. Each must end in a structured error that says
// which argument to fix or which tool to call, and none may change the task.

/// The task as `task_get` reports it: its status and its lease epoch.
async fn task_state(agent: &mut Agent, task: &str) -> (String, Option<i64>) {
    let detail = agent.call("task_get", json!({"task_id": task})).await.ok();
    (
        detail["status"].as_str().unwrap().to_owned(),
        detail["lease"]["epoch"].as_i64(),
    )
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_epoch_sent_as_a_string_is_refused_naming_the_argument(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();

    let refused = agent
        .call("task_renew", json!({"task_id": task, "lease_epoch": "1"}))
        .await;

    assert_eq!(refused.code(), "VALIDATION_FAILED", "{refused:?}");
    assert_eq!(refused.value["field"], "lease_epoch");
    assert_eq!(refused.value["received"], "string \"1\"");
    let expected = refused.value["expected"].as_str().unwrap();
    assert!(expected.starts_with("an integer."), "{expected}");
    assert!(expected.contains("task_claim"), "{expected}");
    assert_eq!(refused.value["http_status"], Value::Null);
    assert!(
        refused.value["message"]
            .as_str()
            .unwrap()
            .contains("lease_epoch")
    );
    // Nothing was coerced and nothing changed: the integer still works.
    agent
        .call("task_renew", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_missing_epoch_is_reported_as_missing_and_the_lease_is_kept(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();

    let refused = agent.call("task_release", json!({"task_id": task})).await;

    assert_eq!(refused.code(), "VALIDATION_FAILED", "{refused:?}");
    assert_eq!(refused.value["field"], "lease_epoch");
    assert_eq!(refused.value["received"], "missing");
    assert!(
        refused.value["expected"]
            .as_str()
            .unwrap()
            .starts_with("an integer")
    );
    assert_eq!(
        task_state(&mut agent, task).await,
        ("claimed".to_owned(), Some(1))
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_smuggled_argument_is_named_and_its_value_never_echoed(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let refused = agent
        .call(
            "task_claim",
            json!({"task_id": world.task_id, "token": world.token_b}),
        )
        .await;

    assert_eq!(refused.code(), "VALIDATION_FAILED");
    assert_eq!(refused.value["field"], "token");
    assert!(
        refused.value["expected"]
            .as_str()
            .unwrap()
            .starts_with("one of: task_id")
    );
    assert!(!refused.value.to_string().contains(&world.token_b));
    assert_eq!(
        task_state(&mut agent, &world.task_id).await,
        ("ready".to_owned(), None)
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_id_that_is_not_a_uuid_is_named_with_what_it_should_be(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let refused = agent
        .call("task_claim", json!({"task_id": "the first task"}))
        .await;

    assert_eq!(refused.code(), "VALIDATION_FAILED");
    assert_eq!(refused.value["field"], "task_id");
    assert!(
        refused.value["expected"]
            .as_str()
            .unwrap()
            .starts_with("a UUID string")
    );
    assert_eq!(refused.value["received"], "string \"the first task\"");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_proposal_before_a_claim_says_to_claim_first(pool: PgPool) {
    let world = World::new(pool).await;
    world.host_reports_the_result().await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();

    let refused = agent
        .call(
            "change_propose",
            json!({"task_id": task, "lease_epoch": 1, "result_sha": RESULT_SHA, "branch": BRANCH}),
        )
        .await;

    assert!(refused.is_error, "{refused:?}");
    assert_eq!(refused.value["retryable"], false);
    assert!(refused.value["idempotency_key"].is_string());
    let hint = refused.value["hint"].as_str().unwrap();
    assert!(hint.contains("task_claim"), "{hint}");
    assert!(hint.contains("change_list"), "{hint}");
    let listed = agent
        .call("change_list", json!({"task_id": task}))
        .await
        .ok();
    assert_eq!(listed["changes"].as_array().unwrap().len(), 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_new_key_after_an_uncertain_proposal_points_at_change_list(pool: PgPool) {
    let world = World::new(pool).await;
    world.host_reports_the_result().await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    let proposal = |key: &str| {
        json!({
            "task_id": task, "lease_epoch": 1, "result_sha": RESULT_SHA,
            "branch": BRANCH, "idempotency_key": key,
        })
    };
    let first = agent
        .call("change_propose", proposal("attempt-1"))
        .await
        .ok();

    // The answer was lost, and the model asks again under a key of its own.
    let again = agent.call("change_propose", proposal("attempt-2")).await;

    assert_eq!(again.code(), "CONFLICT", "{again:?}");
    assert_eq!(again.value["retryable"], false);
    assert_eq!(again.value["idempotency_key"], "attempt-2");
    let hint = again.value["hint"].as_str().unwrap();
    assert!(hint.contains("change_list"), "{hint}");
    assert!(
        hint.contains("never retry with a new idempotency_key"),
        "{hint}"
    );

    // Retrying the first attempt under its own key replays the first answer.
    let replay = agent
        .call("change_propose", proposal("attempt-1"))
        .await
        .ok();
    assert_eq!(replay, first);
    let listed = agent
        .call("change_list", json!({"task_id": task}))
        .await
        .ok();
    assert_eq!(listed["changes"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_renewal_after_expiry_says_to_claim_again_and_the_next_step_works(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    sqlx::query("UPDATE leases SET expires_at = now() - interval '1 second'")
        .execute(&world.pool)
        .await
        .unwrap();

    let refused = agent
        .call("task_renew", json!({"task_id": task, "lease_epoch": 1}))
        .await;

    assert_eq!(refused.code(), "CONFLICT", "{refused:?}");
    assert_eq!(refused.value["retryable"], false);
    let hint = refused.value["hint"].as_str().unwrap();
    assert!(hint.contains("task_get"), "{hint}");
    assert!(hint.contains("task_claim"), "{hint}");

    // The lease was not revived; a fresh claim gets the next epoch, and the
    // `next` it returns is a call that works as it stands.
    let claimed = agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    assert_eq!(claimed["lease_epoch"], 2);
    let next = &claimed["next"];
    assert_eq!(next["tool"], "task_renew");
    let renewed = agent
        .call("task_renew", next["arguments"].clone())
        .await
        .ok();
    assert_eq!(renewed["lease_epoch"], 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_stale_epoch_says_to_stop_and_look_for_other_work(pool: PgPool) {
    let world = World::new(pool).await;
    let mut a = world.agent(&world.token_a).await;
    let mut b = world.agent(&world.token_b).await;
    let task = world.task_id.as_str();
    a.call("task_claim", json!({"task_id": task})).await.ok();
    a.call("task_release", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();
    b.call("task_claim", json!({"task_id": task})).await.ok();

    let stale = a
        .call("task_renew", json!({"task_id": task, "lease_epoch": 1}))
        .await;

    assert_eq!(stale.code(), "STALE_LEASE");
    let hint = stale.value["hint"].as_str().unwrap();
    assert!(hint.contains("Stop working"), "{hint}");
    assert!(hint.contains("task_list"), "{hint}");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn every_mutation_says_what_to_call_next(pool: PgPool) {
    let world = World::new(pool).await;
    world.host_reports_the_result().await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();

    let claimed = agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();
    assert_eq!(claimed["next"]["tool"], "task_renew");
    assert_eq!(
        claimed["next"]["arguments"],
        json!({"task_id": task, "lease_epoch": 1})
    );
    assert_eq!(claimed["next"]["before"], claimed["renew_before"]);
    assert_eq!(claimed["next"]["then"], "change_propose");
    assert!(claimed["max_lease_seconds"].as_u64().unwrap() >= 60);

    let renewed = agent
        .call("task_renew", claimed["next"]["arguments"].clone())
        .await
        .ok();
    assert_eq!(renewed["next"]["tool"], "task_renew");
    assert_eq!(renewed["next"]["before"], renewed["renew_before"]);

    let change = agent
        .call(
            "change_propose",
            json!({"task_id": task, "lease_epoch": 1, "result_sha": RESULT_SHA, "branch": BRANCH}),
        )
        .await
        .ok();
    assert_eq!(change["next"]["tool"], "change_get");
    assert_eq!(change["next"]["arguments"]["change_id"], change["id"]);
    let read = agent
        .call("change_get", change["next"]["arguments"].clone())
        .await
        .ok();
    assert_eq!(read["id"], change["id"]);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_release_points_at_the_ready_tasks(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;
    let task = world.task_id.as_str();
    agent
        .call("task_claim", json!({"task_id": task}))
        .await
        .ok();

    let released = agent
        .call("task_release", json!({"task_id": task, "lease_epoch": 1}))
        .await
        .ok();

    assert_eq!(released["next"]["tool"], "task_list");
    let listed = agent
        .call("task_list", released["next"]["arguments"].clone())
        .await
        .ok();
    assert_eq!(listed["tasks"][0]["id"], task);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_working_loop_is_served_as_instructions_and_as_a_prompt(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let listed = agent.request("prompts/list", json!({})).await;
    let prompts = listed["result"]["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 1, "{listed}");
    assert_eq!(prompts[0]["name"], "magentos_workflow");

    let prompt = agent
        .request("prompts/get", json!({"name": "magentos_workflow"}))
        .await;
    let text = prompt["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert_eq!(
        text, agent.instructions,
        "a harness that serves either one gives the model the same words"
    );
    for word in [
        "task_claim",
        "task_renew",
        "renew_before",
        "change_propose",
        "next",
    ] {
        assert!(text.contains(word), "{word}");
    }

    let unknown = agent
        .request("prompts/get", json!({"name": "something_else"}))
        .await;
    assert!(unknown["error"].is_object(), "{unknown}");
    assert!(
        unknown["error"]["message"]
            .as_str()
            .unwrap()
            .contains("magentos_workflow")
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_tool_list_over_the_wire_fits_the_budget_and_has_no_output_schemas(pool: PgPool) {
    let world = World::new(pool).await;
    let mut agent = world.agent(&world.token_a).await;

    let listed = agent.request("tools/list", json!({})).await;

    let tools = listed["result"]["tools"].as_array().unwrap();
    let size = serde_json::to_string(tools).unwrap().len();
    assert!(size.div_ceil(3) <= 2_500, "{size} bytes");
    for tool in tools {
        assert!(tool.get("outputSchema").is_none(), "{}", tool["name"]);
        assert!(tool["description"].as_str().unwrap().contains("Call this"));
    }
}
