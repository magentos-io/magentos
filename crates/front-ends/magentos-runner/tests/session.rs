//! A session against a fake Magentos API, a real Git repository with a bare
//! `origin`, and a shell script as the harness.

#![cfg(unix)]

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use magentos_contracts::{RegisterRunnerHostRequest, RepositoryId, RunnerHostId};
use magentos_runner::{
    agents::{AGENTS_DIR, AgentCredentials},
    config::Config,
    events::{Event, EventSink, SessionEvent},
    session::{Retired, Shutdown},
    supervisor::{HostReport, Settings, run},
};
use serde_json::{Value, json};
use tokio::sync::watch;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path, query_param},
};

const TOKEN: &str = "mag_runner_test_0123456789";

#[derive(Default)]
struct Recorder(Mutex<Vec<Event>>);

impl EventSink for Recorder {
    fn emit(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

impl Recorder {
    fn kinds(&self) -> Vec<&'static str> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.event.kind())
            .collect()
    }

    fn has(&self, wanted: impl Fn(&SessionEvent) -> bool) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .any(|event| wanted(&event.event))
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A working copy cloned from a bare `origin`, with one commit.
struct Fixture {
    root: PathBuf,
    work: PathBuf,
    origin_url: String,
    base_sha: String,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("magentos-runner-{}", Uuid::new_v4()));
        let origin = root.join("origin.git");
        let work = root.join("work");
        std::fs::create_dir_all(&origin).unwrap();
        git(
            &origin,
            &["init", "--quiet", "--bare", "--initial-branch=main"],
        );
        let origin_url = format!("file://{}", origin.display());
        git(&root, &["clone", "--quiet", &origin_url, "work"]);
        git(&work, &["config", "user.name", "Runner Test"]);
        git(&work, &["config", "user.email", "runner@example.com"]);
        std::fs::write(work.join("README.md"), "hello\n").unwrap();
        git(&work, &["add", "README.md"]);
        git(&work, &["commit", "--quiet", "-m", "Start"]);
        git(
            &work,
            &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
        );
        let base_sha = git(&work, &["rev-parse", "HEAD"]);
        Self {
            root,
            work,
            origin_url,
            base_sha,
        }
    }

    /// The harness: a shell script run in the worktree.
    fn harness(&self, script: &str) -> PathBuf {
        let file = self.root.join(format!("harness-{}.sh", Uuid::new_v4()));
        std::fs::write(&file, script).unwrap();
        file
    }

    fn agent(&self, api: &MockServer) -> AgentCredentials {
        let dir = self.work.join(AGENTS_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fake-1.env");
        std::fs::write(
            &file,
            format!(
                "MAGENTOS_API_URL={}\nMAGENTOS_AGENT_ID={}\nMAGENTOS_AGENT_NAME=fake-1\n\
                 MAGENTOS_AGENT_HARNESS=fake\nMAGENTOS_TOKEN={TOKEN}\n",
                api.uri(),
                Uuid::new_v4()
            ),
        )
        .unwrap();
        AgentCredentials::read(&file).unwrap()
    }

    /// A claim as the server answers it: renewal is due after two thirds of
    /// the lease.
    fn claim(&self, task_id: Uuid, lease_seconds: i64) -> Value {
        let now = Utc::now();
        json!({
            "claimed": {
                "lease": {
                    "task_id": task_id,
                    "status": "claimed",
                    "lease_epoch": 1,
                    "expires_at": now + chrono::Duration::seconds(lease_seconds),
                    "max_lease_seconds": 300,
                    "renew_before": now + chrono::Duration::seconds(lease_seconds - lease_seconds / 3),
                },
                "task": {
                    "id": task_id,
                    "mrn": format!("mrn:io.magentos:task:{task_id}"),
                    "repository_id": Uuid::nil(),
                    "title": "Say hello",
                    "description": "Add hello.txt.",
                    "priority": 0,
                    "base_sha": self.base_sha,
                    "status": "claimed",
                    "version": 2,
                    "created_at": now,
                    "project_id": Uuid::nil(),
                    "owner": null,
                    "repository": {
                        "id": Uuid::nil(),
                        "git_remote_url": self.origin_url,
                        "default_ref": "refs/heads/main",
                        "connection_id": null
                    },
                    "lease": null,
                    "external_link": null
                }
            }
        })
    }
}

async fn api(fixture: &Fixture, task_id: Uuid, claim: Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/tasks"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tasks": []})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/tasks/next"))
        .respond_with(ResponseTemplate::new(200).set_body_json(claim))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/tasks/next"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"claimed": null})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{task_id}/release")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": task_id,
            "mrn": format!("mrn:io.magentos:task:{task_id}"),
            "repository_id": Uuid::nil(),
            "title": "Say hello",
            "priority": 0,
            "base_sha": fixture.base_sha,
            "status": "ready",
            "version": 3,
            "created_at": Utc::now(),
        })))
        .mount(&server)
        .await;
    server
}

/// The runner host every test run reports.
const HOST: Uuid = Uuid::from_u128(0x5eed);

async fn run_one(
    fixture: &Fixture,
    server: &MockServer,
    config: &str,
) -> (Vec<(String, Retired)>, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::default());
    let (_stop, shutdown) = watch::channel(Shutdown::Run);
    let settings = Settings {
        root: fixture.work.clone(),
        repository_id: RepositoryId(Uuid::nil()),
        agents: vec![fixture.agent(server)],
        config: Config::parse(config).unwrap(),
        max_tasks: Some(1),
        user_agent: "magentos-runner-test".to_owned(),
        host: Some(HostReport {
            id: RunnerHostId(HOST),
            request: RegisterRunnerHostRequest {
                name: "test-host".to_owned(),
                ..RegisterRunnerHostRequest::default()
            },
        }),
    };
    let retired = tokio::time::timeout(
        Duration::from_secs(60),
        run(settings, recorder.clone(), shutdown),
    )
    .await
    .expect("the session ends")
    .unwrap();
    (retired, recorder)
}

fn config(harness: &Path, extra: &str) -> String {
    format!(
        "[harness.fake]\ncommand = [\"sh\", \"{}\"]\n\n{extra}",
        harness.display()
    )
}

async fn requests_to(server: &MockServer, suffix: &str) -> Vec<wiremock::Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path().ends_with(suffix))
        .collect()
}

#[tokio::test]
async fn a_task_is_worked_checked_pushed_and_proposed() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{task_id}/changes")))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            ResponseTemplate::new(201).set_body_json(json!({
                "id": Uuid::new_v4(),
                "mrn": format!("mrn:io.magentos:change:{}", Uuid::new_v4()),
                "task_id": task_id,
                "proposed_by": Uuid::new_v4(),
                "lease_epoch": body["lease_epoch"],
                "base_sha": "a".repeat(40),
                "result_sha": body["result_sha"],
                "branch": body["branch"],
                "status": "proposed",
                "version": 1,
                "created_at": Utc::now(),
            }))
        })
        .expect(1)
        .mount(&server)
        .await;
    let harness = fixture.harness(
        "test -z \"$MAGENTOS_TOKEN\" || exit 9\n\
         echo working\n\
         echo hello > hello.txt\n\
         git add hello.txt\n\
         git commit --quiet -m 'Add hello'\n\
         echo left over > notes.txt\n",
    );
    let checks = "[[checks]]\nname = \"hello\"\nrun = \"test -f hello.txt\"\n";

    let (retired, events) = run_one(&fixture, &server, &config(&harness, checks)).await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    let branch = format!("magentos/{task_id}-e1");
    let pushed = git(&fixture.root.join("origin.git"), &["rev-parse", &branch]);
    let proposals = requests_to(&server, "/changes").await;
    let body: Value = serde_json::from_slice(&proposals[0].body).unwrap();
    assert_eq!(body["branch"], branch);
    assert_eq!(body["result_sha"], pushed);
    assert_eq!(body["lease_epoch"], 1);
    assert_eq!(
        proposals[0].headers["idempotency-key"],
        format!("runner-propose:{task_id}:1:{pushed}").as_str()
    );
    // The runner committed what the harness left, on top of its commit.
    let files = git(
        &fixture.root.join("origin.git"),
        &["ls-tree", "--name-only", &branch],
    );
    assert_eq!(
        files.lines().collect::<Vec<_>>(),
        ["README.md", "hello.txt", "notes.txt"]
    );
    assert_eq!(git(&fixture.work, &["worktree", "list"]).lines().count(), 1);
    assert!(requests_to(&server, "/release").await.is_empty());
    let next: Value = serde_json::from_slice(&requests_to(&server, "/next").await[0].body).unwrap();
    assert_eq!(next["repository_id"], Uuid::nil().to_string());
    assert!(events.kinds().contains(&"checks"));
    let registered = requests_to(&server, &format!("/v1/runner-hosts/{HOST}")).await;
    assert_eq!(registered.len(), 1, "the session registered its host");
    assert_eq!(registered[0].method.as_str(), "PUT");
    let body: Value = serde_json::from_slice(&registered[0].body).unwrap();
    assert_eq!(body["name"], "test-host");
}

#[tokio::test]
async fn through_the_proxy_a_session_pushes_with_its_agent_token() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let mut claim = fixture.claim(task_id, 300);
    // The working copy's own remote does not matter through the proxy.
    claim["claimed"]["task"]["repository"]["git_remote_url"] =
        json!("https://github.com/acme/other.git");
    // The fake API serves no Git, so the push is refused and the task given back.
    let server = api(&fixture, task_id, claim).await;
    let harness = fixture.harness(
        "echo hello > hello.txt\n\
         git add hello.txt\n\
         git commit --quiet -m 'Add hello'\n",
    );

    let (retired, events) = run_one(
        &fixture,
        &server,
        &config(&harness, "[runner]\ngit = \"proxy\"\n"),
    )
    .await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    let proxy = format!("/git/{}.git/info/refs", Uuid::nil());
    let git_requests = requests_to(&server, &proxy).await;
    assert!(!git_requests.is_empty(), "the push went to the proxy");
    for request in &git_requests {
        assert_eq!(
            request.headers["authorization"],
            format!("Bearer {TOKEN}").as_str()
        );
    }
    let branch = format!("magentos/{task_id}-e1");
    assert!(
        git(
            &fixture.root.join("origin.git"),
            &["branch", "--list", &branch]
        )
        .is_empty(),
        "nothing reached origin"
    );
    assert_eq!(requests_to(&server, "/release").await.len(), 1);
    assert!(events.has(|event| matches!(
        event,
        SessionEvent::Released { reason, .. } if reason.starts_with("cannot push")
    )));
}

#[tokio::test]
async fn a_harness_that_dies_gives_its_task_back() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    let harness = fixture.harness("echo nope >&2\nexit 3\n");

    let (retired, events) = run_one(&fixture, &server, &config(&harness, "")).await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    let releases = requests_to(&server, "/release").await;
    assert_eq!(releases.len(), 1);
    assert_eq!(
        releases[0].headers["idempotency-key"],
        format!("runner-release:{task_id}:1").as_str()
    );
    assert!(requests_to(&server, "/changes").await.is_empty());
    assert!(events.has(|event| matches!(event, SessionEvent::HarnessExited { code: Some(3) })));
    assert!(events.has(|event| matches!(event, SessionEvent::Kept { .. })));
}

#[tokio::test]
async fn an_idle_harness_is_stopped_and_its_task_given_back() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    let harness = fixture.harness("sleep 30\n");
    let lease = "[lease]\nheartbeat = 1\nidle_timeout = 2\n";
    let started = std::time::Instant::now();

    let (_, events) = run_one(&fixture, &server, &config(&harness, lease)).await;

    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(requests_to(&server, "/release").await.len(), 1);
    assert!(events.has(|event| matches!(
        event,
        SessionEvent::Released { reason, .. } if reason.contains("no activity")
    )));
}

#[tokio::test]
async fn an_active_harness_renews_and_a_lost_lease_is_not_released() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 3)).await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{task_id}/renew")))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({
            "code": "STALE_LEASE", "message": "the lease moved on", "retryable": false,
        })))
        .mount(&server)
        .await;
    let harness = fixture.harness("while true; do echo thinking; sleep 0.2; done\n");
    let lease = "[lease]\nheartbeat = 1\n";

    let (_, events) = run_one(&fixture, &server, &config(&harness, lease)).await;

    let renewals = requests_to(&server, "/renew").await;
    assert_eq!(renewals.len(), 1);
    assert_eq!(
        renewals[0].headers["idempotency-key"],
        format!("runner-renew:{task_id}:1:0").as_str()
    );
    assert!(requests_to(&server, "/release").await.is_empty());
    assert!(requests_to(&server, "/changes").await.is_empty());
    assert!(events.has(|event| matches!(event, SessionEvent::LeaseLost { .. })));
}

#[tokio::test]
async fn checks_get_the_task_secrets_and_the_harness_only_its_own() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/tasks/{task_id}/secrets")))
        .and(query_param("lease_epoch", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"secrets": [
            {"name": "DB_URL", "value": "postgres://hidden", "exposure": "checks",
             "scope": {"kind": "project", "id": Uuid::nil()}},
            {"name": "API_KEY", "value": "sk-shown", "exposure": "harness",
             "scope": {"kind": "project", "id": Uuid::nil()}},
        ]})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{task_id}/changes")))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            ResponseTemplate::new(201).set_body_json(json!({
                "id": Uuid::new_v4(),
                "mrn": format!("mrn:io.magentos:change:{}", Uuid::new_v4()),
                "task_id": task_id,
                "proposed_by": Uuid::new_v4(),
                "lease_epoch": body["lease_epoch"],
                "base_sha": "a".repeat(40),
                "result_sha": body["result_sha"],
                "branch": body["branch"],
                "status": "proposed",
                "version": 1,
                "created_at": Utc::now(),
            }))
        })
        .expect(1)
        .mount(&server)
        .await;
    let harness = fixture.harness(
        "echo \"db=${DB_URL:-unset} key=${API_KEY:-unset}\" > seen.txt\n\
         git add seen.txt\n\
         git commit --quiet -m 'Record what the harness sees'\n",
    );
    let checks = "[[checks]]\nname = \"db\"\nrun = 'test \"$DB_URL\" = postgres://hidden'\n";

    let (retired, _) = run_one(&fixture, &server, &config(&harness, checks)).await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    let seen = git(
        &fixture.root.join("origin.git"),
        &["show", &format!("magentos/{task_id}-e1:seen.txt")],
    );
    assert_eq!(seen, "db=unset key=sk-shown");
    assert!(requests_to(&server, "/release").await.is_empty());
}

/// Analytics accepting every report.
async fn accept_reports(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/analytics/v1/events"))
        .respond_with(|request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let results: Vec<Value> = body["events"]
                .as_array()
                .unwrap()
                .iter()
                .map(|event| json!({"id": event["id"], "outcome": "accepted"}))
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({"results": results}))
        })
        .mount(server)
        .await;
}

async fn reports(server: &MockServer) -> Vec<Value> {
    let mut reports = Vec::new();
    for request in requests_to(server, "/analytics/v1/events").await {
        assert_eq!(
            request.headers["authorization"],
            format!("Bearer {TOKEN}").as_str()
        );
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        reports.extend(body["events"].as_array().unwrap().iter().cloned());
    }
    reports
}

#[tokio::test]
async fn a_session_reports_its_phases_checks_and_tokens() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    accept_reports(&server).await;
    let harness = fixture.harness(
        "echo '{\"type\":\"system\",\"model\":\"claude-opus-5-5\"}'\n\
         echo '{\"type\":\"result\",\"usage\":{\"input_tokens\":120,\"output_tokens\":30}}'\n\
         exit 3\n",
    );
    let checks = "[[checks]]\nname = \"never\"\nrun = \"true\"\n";

    run_one(&fixture, &server, &config(&harness, checks)).await;

    let reports = reports(&server).await;
    let mut kinds: Vec<String> = reports
        .iter()
        .map(|report| match report["type"].as_str().unwrap() {
            "phase" => format!(
                "{}:{}",
                report["phase"].as_str().unwrap(),
                report["succeeded"]
            ),
            other => other.to_owned(),
        })
        .collect();
    kinds.sort();
    // The harness failed, so no check ran and nothing was pushed.
    assert_eq!(
        kinds,
        ["clone:true", "harness:false", "prepare:true", "usage"]
    );
    for report in &reports {
        assert_eq!(report["task_id"], task_id.to_string());
        assert_eq!(report["lease_epoch"], 1);
    }
    let usage = reports
        .iter()
        .find(|report| report["type"] == "usage")
        .unwrap();
    assert_eq!(usage["model"], "claude-opus-5-5");
    assert_eq!(
        (
            usage["input_tokens"].as_u64(),
            usage["output_tokens"].as_u64()
        ),
        (Some(120), Some(30))
    );
}

#[tokio::test]
async fn checks_are_reported_one_by_one_and_telemetry_can_be_turned_off() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    accept_reports(&server).await;
    // Nothing committed: the task is released after the checks.
    let harness = fixture.harness("echo working\n");
    let checks = "[[checks]]\nname = \"lint\"\nrun = \"true\"\n\n\
                  [[checks]]\nname = \"test\"\nrun = \"sleep 1\"\n";

    run_one(&fixture, &server, &config(&harness, checks)).await;

    let reports = reports(&server).await;
    let checks: Vec<&Value> = reports
        .iter()
        .filter(|report| report["type"] == "check")
        .collect();
    let names: Vec<&str> = checks
        .iter()
        .map(|check| check["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["lint", "test"]);
    assert_eq!(
        checks[0]["ended_at"], checks[1]["started_at"],
        "one after the other"
    );
    assert!(
        reports
            .iter()
            .any(|report| report["phase"] == "checks" && report["succeeded"] == true)
    );

    let fixture = Fixture::new();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    accept_reports(&server).await;
    let harness = fixture.harness("echo working\n");
    let quiet = format!("[runner]\ntelemetry = false\n\n{checks}", checks = "");
    run_one(&fixture, &server, &config(&harness, &quiet)).await;
    assert!(
        requests_to(&server, "/analytics/v1/events")
            .await
            .is_empty()
    );
}

/// With the Docker executor, the harness and the checks run in a container
/// limited to the task's reservation, and the runner pushes from the host.
/// Runs when `MAGENTOS_TEST_DOCKER_IMAGE` names a local image with `sh` and
/// `git`, such as `magentos-shell:latest`.
#[tokio::test]
async fn the_docker_executor_runs_a_task_in_a_limited_container() {
    let Ok(image) = std::env::var("MAGENTOS_TEST_DOCKER_IMAGE") else {
        eprintln!("MAGENTOS_TEST_DOCKER_IMAGE is not set: skipped");
        return;
    };
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let mut claim = fixture.claim(task_id, 300);
    claim["claimed"]["task"]["requirements"] =
        json!({"io.magentos.task.requires.capacity.memory": "1gib"});
    let server = api(&fixture, task_id, claim).await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/tasks/{task_id}/changes")))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            ResponseTemplate::new(201).set_body_json(json!({
                "id": Uuid::new_v4(),
                "mrn": format!("mrn:io.magentos:change:{}", Uuid::new_v4()),
                "task_id": task_id,
                "proposed_by": Uuid::new_v4(),
                "lease_epoch": body["lease_epoch"],
                "base_sha": "a".repeat(40),
                "result_sha": body["result_sha"],
                "branch": body["branch"],
                "status": "proposed",
                "version": 1,
                "created_at": Utc::now(),
            }))
        })
        .expect(1)
        .mount(&server)
        .await;
    let bin = fixture.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let harness = bin.join("harness.sh");
    std::fs::write(
        &harness,
        "test -f /.dockerenv || exit 7\n\
         cat /sys/fs/cgroup/memory.max > limit.txt\n\
         git add limit.txt\n\
         git commit --quiet -m 'Record the limit'\n",
    )
    .unwrap();
    let config = format!(
        "[runner.executor]\nkind = \"docker\"\nimage = \"{image}\"\nnetwork = \"none\"\n\
         mounts = [\"{bin}:{bin}:ro\"]\n\n\
         [[checks]]\nname = \"inside\"\nrun = \"test -f /.dockerenv\"\n\n{}",
        config(&harness, ""),
        bin = bin.display(),
    );

    let (retired, events) = run_one(&fixture, &server, &config).await;

    assert_eq!(
        retired,
        [("fake-1".to_owned(), Retired::MaxTasks)],
        "{:?}",
        events.kinds()
    );
    assert!(events.kinds().contains(&"container"));
    let branch = format!("magentos/{task_id}-e1");
    let limit = git(
        &fixture.root.join("origin.git"),
        &["show", &format!("{branch}:limit.txt")],
    );
    assert_eq!(
        limit,
        (1024 * 1024 * 1024).to_string(),
        "1gib reserved, 1gib enforced"
    );
    let left = Command::new("docker")
        .args([
            "ps",
            "--all",
            "--quiet",
            "--filter",
            &format!("name=magentos-{task_id}"),
        ])
        .output()
        .unwrap();
    assert!(left.stdout.is_empty(), "the container is removed");
}
