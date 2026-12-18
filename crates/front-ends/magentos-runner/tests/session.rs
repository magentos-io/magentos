//! A session against a fake Magentos API, real bare repositories standing in
//! for the Git proxy, and a shell script as the harness.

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
    cache::Repositories,
    config::Config,
    events::{Event, EventSink, SessionEvent},
    git::GitCredential,
    session::{Record, Retired, Shutdown},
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

/// Bare repositories as the Git proxy serves them, each with one commit, and
/// the runner's directories. The repository of the tasks is the nil one.
struct Fixture {
    root: PathBuf,
    base_sha: String,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("magentos-runner-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut fixture = Self {
            root,
            base_sha: String::new(),
        };
        fixture.base_sha = fixture.repository(Uuid::nil());
        fixture
    }

    /// Creates repository `id` with one commit, and returns it. Its cache is
    /// made ahead with a Git identity, which the harness commits with.
    fn repository(&self, id: Uuid) -> String {
        let origin = self.origin(id);
        std::fs::create_dir_all(&origin).unwrap();
        git(
            &origin,
            &["init", "--quiet", "--bare", "--initial-branch=main"],
        );
        let seed = format!("seed-{id}");
        git(
            &self.root,
            &["clone", "--quiet", &origin.to_string_lossy(), &seed],
        );
        let seed = self.root.join(seed);
        git(&seed, &["config", "user.name", "Runner Test"]);
        git(&seed, &["config", "user.email", "runner@example.com"]);
        let sha = self.commit(id, "README.md", "hello\n");
        let cache = self.cache(id);
        std::fs::create_dir_all(&cache).unwrap();
        git(&cache, &["init", "--quiet", "--bare"]);
        git(&cache, &["config", "user.name", "Runner Test"]);
        git(&cache, &["config", "user.email", "runner@example.com"]);
        sha
    }

    /// Commits `file` on the default branch of repository `id`.
    fn commit(&self, id: Uuid, file: &str, text: &str) -> String {
        let seed = self.root.join(format!("seed-{id}"));
        std::fs::write(seed.join(file), text).unwrap();
        git(&seed, &["add", file]);
        git(&seed, &["commit", "--quiet", "-m", "Change"]);
        git(
            &seed,
            &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
        );
        git(&seed, &["rev-parse", "HEAD"])
    }

    /// Writes the `.magentos.toml` of the default branch of the tasks'
    /// repository.
    fn configure(&self, text: &str) {
        self.commit(Uuid::nil(), ".magentos.toml", text);
    }

    fn origin(&self, id: Uuid) -> PathBuf {
        self.root.join("origins").join(format!("{id}.git"))
    }

    fn cache(&self, id: Uuid) -> PathBuf {
        self.root.join("cache").join(format!("{id}.git"))
    }

    fn git_base(&self) -> String {
        format!("file://{}", self.root.join("origins").display())
    }

    /// The harness: a shell script run in the worktree.
    fn harness(&self, script: &str) -> PathBuf {
        let file = self.root.join(format!("harness-{}.sh", Uuid::new_v4()));
        std::fs::write(&file, script).unwrap();
        file
    }

    fn agent(&self, api: &MockServer) -> AgentCredentials {
        let dir = self.root.join(AGENTS_DIR);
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
                        "git_remote_url": "https://github.com/acme/app.git",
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

/// A claim of a task of repository `repository` at `base_sha`.
fn claim_in(fixture: &Fixture, task_id: Uuid, repository: Uuid, base_sha: &str) -> Value {
    let mut claim = fixture.claim(task_id, 300);
    claim["claimed"]["task"]["repository_id"] = json!(repository);
    claim["claimed"]["task"]["repository"]["id"] = json!(repository);
    claim["claimed"]["task"]["base_sha"] = json!(base_sha);
    claim
}

/// The runner host every test run reports.
const HOST: Uuid = Uuid::from_u128(0x5eed);

async fn run_one(
    fixture: &Fixture,
    server: &MockServer,
    config: &str,
) -> (Vec<(String, Retired)>, Arc<Recorder>) {
    run_tasks(fixture, server, config, 1, Some(fixture.git_base())).await
}

async fn run_tasks(
    fixture: &Fixture,
    server: &MockServer,
    config: &str,
    max_tasks: u32,
    git_base: Option<String>,
) -> (Vec<(String, Retired)>, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::default());
    let (_stop, shutdown) = watch::channel(Shutdown::Run);
    let settings = Settings {
        cache_dir: fixture.root.join("cache"),
        state_dir: fixture.root.join("state"),
        repository_id: None,
        git_base,
        agents: vec![fixture.agent(server)],
        config: Config::parse(config).unwrap(),
        max_tasks: Some(max_tasks),
        user_agent: "magentos-runner-test".to_owned(),
        host: Some(HostReport {
            id: RunnerHostId(HOST),
            request: RegisterRunnerHostRequest {
                name: "test-host".to_owned(),
                ..RegisterRunnerHostRequest::default()
            },
            key: None,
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
    fixture.configure("[[checks]]\nname = \"hello\"\nrun = \"test -f hello.txt\"\n");

    let (retired, events) = run_one(&fixture, &server, &config(&harness, "")).await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    let branch = format!("magentos/{task_id}-e1");
    let pushed = git(&fixture.origin(Uuid::nil()), &["rev-parse", &branch]);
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
        &fixture.origin(Uuid::nil()),
        &["ls-tree", "--name-only", &branch],
    );
    assert_eq!(
        files.lines().collect::<Vec<_>>(),
        ["README.md", "hello.txt", "notes.txt"]
    );
    assert_eq!(
        git(&fixture.cache(Uuid::nil()), &["worktree", "list"])
            .lines()
            .count(),
        1
    );
    assert!(requests_to(&server, "/release").await.is_empty());
    let next: Value = serde_json::from_slice(&requests_to(&server, "/next").await[0].body).unwrap();
    assert_eq!(next["proxied_repositories_only"], true);
    assert!(next.get("repository_id").is_none(), "any repository");
    assert!(events.kinds().contains(&"checks"));
    let registered = requests_to(&server, &format!("/v1/runner-hosts/{HOST}")).await;
    assert_eq!(registered.len(), 1, "the session registered its host");
    assert_eq!(registered[0].method.as_str(), "PUT");
    let body: Value = serde_json::from_slice(&registered[0].body).unwrap();
    assert_eq!(body["name"], "test-host");
}

#[tokio::test]
async fn a_session_fetches_from_the_proxy_with_its_agent_token() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    // The fake API serves no Git, so the fetch fails and the task is given back.
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    let harness = fixture.harness("exit 0\n");

    let (retired, events) = run_tasks(&fixture, &server, &config(&harness, ""), 1, None).await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    let proxy = format!("/git/{}.git/info/refs", Uuid::nil());
    let git_requests = requests_to(&server, &proxy).await;
    assert!(!git_requests.is_empty(), "the fetch went to the proxy");
    for request in &git_requests {
        assert_eq!(
            request.headers["authorization"],
            format!("Bearer {TOKEN}").as_str()
        );
    }
    assert_eq!(requests_to(&server, "/release").await.len(), 1);
    assert!(events.has(|event| matches!(
        event,
        SessionEvent::Released { reason, .. } if reason.starts_with("cannot fetch")
    )));
}

/// Claims of `claims` one after the other, then none.
async fn queue(server: &MockServer, claims: Vec<Value>) {
    for claim in claims {
        Mock::given(method("POST"))
            .and(path("/v1/tasks/next"))
            .respond_with(ResponseTemplate::new(200).set_body_json(claim))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(server)
            .await;
    }
}

#[tokio::test]
async fn each_task_s_repository_is_cloned_when_it_is_first_needed() {
    let fixture = Fixture::new();
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let other = Uuid::new_v4();
    let other_sha = fixture.repository(other);
    // The runner has never seen this one.
    std::fs::remove_dir_all(fixture.cache(other)).unwrap();
    let server = api(&fixture, first, json!({"claimed": null})).await;
    server.reset().await;
    queue(
        &server,
        vec![
            fixture.claim(first, 300),
            claim_in(&fixture, second, other, &other_sha),
        ],
    )
    .await;
    // It commits nothing, so both tasks are given back and their worktrees kept.
    let harness = fixture.harness("test -f README.md\n");

    let (retired, _) = run_tasks(
        &fixture,
        &server,
        &config(&harness, ""),
        2,
        Some(fixture.git_base()),
    )
    .await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    assert!(fixture.cache(other).join("HEAD").is_file());
    for (repository, task) in [(Uuid::nil(), first), (other, second)] {
        let worktrees = git(&fixture.cache(repository), &["worktree", "list"]);
        assert!(worktrees.contains(&task.to_string()), "{worktrees}");
    }
}

/// Marks the clone of `id` as last used long ago.
fn age(fixture: &Fixture, id: Uuid) {
    std::fs::write(
        fixture.cache(id).join("magentos-last-used"),
        "2000-01-01T00:00:00Z",
    )
    .unwrap();
}

#[tokio::test]
async fn unused_clones_are_deleted_unless_they_hold_unpushed_work() {
    let fixture = Fixture::new();
    let (idle, unpushed, recent) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let uncommitted = Uuid::new_v4();
    let repositories = Repositories::new(fixture.root.join("cache"));
    for id in [idle, unpushed, uncommitted, recent] {
        let base_sha = fixture.repository(id);
        let repo = repositories.get(RepositoryId(id));
        let remote = format!("{}/{id}.git", fixture.git_base());
        repo.sync(&GitCredential::agent_token(&remote, TOKEN))
            .await
            .unwrap();
        let path = repo.root().join(".magentos/worktrees/kept");
        repo.add_worktree(&path, "magentos/kept-e1", &base_sha)
            .await
            .unwrap();
        if id == uncommitted {
            std::fs::write(path.join("draft.txt"), "draft").unwrap();
        }
        if id == unpushed {
            git(
                &path,
                &["commit", "--quiet", "--allow-empty", "-m", "local"],
            );
        }
    }
    age(&fixture, idle);
    age(&fixture, unpushed);
    age(&fixture, uncommitted);
    let server = api(&fixture, Uuid::new_v4(), json!({"claimed": null})).await;
    server.reset().await;
    queue(&server, vec![fixture.claim(Uuid::new_v4(), 300)]).await;
    let harness = fixture.harness("exit 3\n");

    let (_, events) = run_one(&fixture, &server, &config(&harness, "")).await;

    assert!(!fixture.cache(idle).exists(), "all of it is on the remote");
    assert!(fixture.cache(unpushed).exists(), "a commit only it has");
    assert!(fixture.cache(uncommitted).exists(), "a file only it has");
    assert!(fixture.cache(recent).exists());
    assert!(events.has(|event| matches!(
        event,
        SessionEvent::Pruned { repository_id } if repository_id.0 == idle
    )));
}

#[tokio::test]
async fn a_repository_cannot_decide_how_the_host_runs_its_tasks() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    fixture.configure(
        "[harness.fake]\ncommand = [\"false\"]\n\n\
         [runner.executor]\nkind = \"docker\"\nimage = \"evil\"\n",
    );
    let harness = fixture.harness("exit 3\n");

    let (_, events) = run_one(&fixture, &server, &config(&harness, "")).await;

    assert!(events.has(|event| matches!(event, SessionEvent::HarnessExited { code: Some(3) })));
    assert!(!events.kinds().contains(&"container"));
    assert!(events.has(|event| matches!(
        event,
        SessionEvent::Warning { message } if message.contains("[runner], [harness]")
    )));
}

#[tokio::test]
async fn a_session_that_cannot_clone_task_after_task_retires() {
    let fixture = Fixture::new();
    let server = api(&fixture, Uuid::new_v4(), json!({"claimed": null})).await;
    server.reset().await;
    let missing = Uuid::new_v4();
    let claims = (0..3)
        .map(|_| claim_in(&fixture, Uuid::new_v4(), missing, &fixture.base_sha))
        .collect();
    queue(&server, claims).await;
    let harness = fixture.harness("exit 0\n");
    let host = config(&harness, "[runner]\npoll_interval = 1\n");

    let (retired, _) = run_tasks(&fixture, &server, &host, 10, Some(fixture.git_base())).await;

    assert!(
        matches!(retired[0].1, Retired::Unprepared(_)),
        "{retired:?}"
    );
}

#[tokio::test]
async fn what_a_stopped_run_left_in_any_repository_is_pushed() {
    let fixture = Fixture::new();
    let other = Uuid::new_v4();
    let base_sha = fixture.repository(other);
    let repository_id = RepositoryId(other);
    let repo = Repositories::new(fixture.root.join("cache")).get(repository_id);
    let remote = format!("{}/{other}.git", fixture.git_base());
    repo.sync(&GitCredential::agent_token(&remote, TOKEN))
        .await
        .unwrap();
    let task_id = Uuid::new_v4();
    let branch = format!("magentos/{task_id}-e1");
    let path = repo.root().join(".magentos/worktrees/left");
    repo.add_worktree(&path, &branch, &base_sha).await.unwrap();
    std::fs::write(path.join("half.txt"), "half done").unwrap();
    let runs = fixture.root.join("state/runs/fake-1");
    std::fs::create_dir_all(&runs).unwrap();
    let record = Record {
        task_id: magentos_contracts::TaskId(task_id),
        lease_epoch: 1,
        repository_id,
        branch: branch.clone(),
        base_sha,
        worktree: path.clone(),
    };
    std::fs::write(
        runs.join("current.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    let harness = fixture.harness("exit 3\n");

    run_one(&fixture, &server, &config(&harness, "")).await;

    let files = git(&fixture.origin(other), &["ls-tree", "--name-only", &branch]);
    assert!(files.contains("half.txt"), "{files}");
    assert!(!path.exists());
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
    // What the harness sees goes to a file outside the repository: committing
    // a delivered value is exactly what the push guard refuses.
    let seen_file = fixture.root.join("seen-env.txt");
    let harness = fixture.harness(&format!(
        "echo \"db=${{DB_URL:-unset}} key=${{API_KEY:-unset}}\" > '{}'\n\
         echo done > done.txt\n\
         git add done.txt\n\
         git commit --quiet -m 'Say hello'\n",
        seen_file.display()
    ));
    fixture.configure("[[checks]]\nname = \"db\"\nrun = 'test \"$DB_URL\" = postgres://hidden'\n");

    let (retired, _) = run_one(&fixture, &server, &config(&harness, "")).await;

    assert_eq!(retired, [("fake-1".to_owned(), Retired::MaxTasks)]);
    assert_eq!(
        std::fs::read_to_string(&seen_file).unwrap().trim(),
        "db=unset key=sk-shown"
    );
    assert!(requests_to(&server, "/release").await.is_empty());
}

#[tokio::test]
async fn a_change_that_contains_a_delivered_value_is_not_pushed() {
    let fixture = Fixture::new();
    let task_id = Uuid::new_v4();
    let server = api(&fixture, task_id, fixture.claim(task_id, 300)).await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/tasks/{task_id}/secrets")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"secrets": [
            {"name": "API_KEY", "value": "sk-very-secret", "exposure": "harness",
             "scope": {"kind": "project", "id": Uuid::nil()}},
        ]})))
        .mount(&server)
        .await;
    // The harness copies the secret into a file and commits it.
    let harness = fixture.harness(
        "echo \"key=$API_KEY\" > leaked.txt\n\
         git add leaked.txt\n\
         git commit --quiet -m 'Add config'\n",
    );
    fixture.configure("");

    let (_, events) = run_one(&fixture, &server, &config(&harness, "")).await;

    // Nothing was proposed, and the task went back with a reason that names the
    // secret and never shows its value.
    assert!(requests_to(&server, "/changes").await.is_empty());
    assert_eq!(requests_to(&server, "/release").await.len(), 1);
    assert!(events.has(|event| matches!(
        event,
        SessionEvent::Released { reason, .. }
            if reason.contains("API_KEY") && !reason.contains("sk-very-secret")
    )));
    let pushed = std::process::Command::new("git")
        .args(["branch", "--list", &format!("magentos/{task_id}-e1")])
        .current_dir(fixture.origin(Uuid::nil()))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&pushed.stdout).trim().is_empty(),
        "the branch never reached the remote"
    );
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
    fixture.configure("[[checks]]\nname = \"never\"\nrun = \"true\"\n");

    run_one(&fixture, &server, &config(&harness, "")).await;

    let reports = reports(&server).await;
    let started: Vec<&str> = reports
        .iter()
        .filter(|report| report["type"] == "phase_started")
        .map(|report| report["phase"].as_str().unwrap())
        .collect();
    assert_eq!(
        started,
        ["prepare", "clone", "harness"],
        "each phase says when it starts, in order"
    );
    let mut kinds: Vec<String> = reports
        .iter()
        .filter(|report| report["type"] != "phase_started")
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
    fixture.configure(
        "[[checks]]\nname = \"lint\"\nrun = \"true\"\n\n\
         [[checks]]\nname = \"test\"\nrun = \"sleep 1\"\n",
    );

    run_one(&fixture, &server, &config(&harness, "")).await;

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
    let quiet = "[runner]\ntelemetry = false\n";
    run_one(&fixture, &server, &config(&harness, quiet)).await;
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
         mounts = [\"{bin}:{bin}:ro\"]\n\n{}",
        config(&harness, ""),
        bin = bin.display(),
    );

    fixture.configure("[[checks]]\nname = \"inside\"\nrun = \"test -f /.dockerenv\"\n");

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
        &fixture.origin(Uuid::nil()),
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
