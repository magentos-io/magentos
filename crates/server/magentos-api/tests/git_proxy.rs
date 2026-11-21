//! The Git proxy driven by a real Git client, against a real PostgreSQL.
//!
//! The "host" is a bare repository on disk (`file://`), so these tests prove
//! what the proxy accepts and forwards, not how GitHub authenticates. Requires
//! `DATABASE_URL` and `git` on the `PATH`.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

use magentos_api::{GitProxySettings, app_with_git_proxy};
use magentos_auth_token::testing::TestIssuer;
use magentos_contracts::ProjectId;
use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use url::Url;
use uuid::Uuid;

const OPERATOR_TOKEN: &str = "git-proxy-test-operator-token-0123456789";
const ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// A directory removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("magentos-git-proxy-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `git args` in `dir`, isolated from the user's Git configuration.
async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join(".no-global-config"))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Agent")
        .env("GIT_AUTHOR_EMAIL", "agent@example.com")
        .env("GIT_COMMITTER_NAME", "Agent")
        .env("GIT_COMMITTER_EMAIL", "agent@example.com")
        .stdin(Stdio::null())
        .output()
        .await
        .expect("git must be installed");
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!("{stdout}\n{stderr}"))
    }
}

async fn ok(dir: &Path, args: &[&str]) -> String {
    git(dir, args)
        .await
        .unwrap_or_else(|error| panic!("git {args:?} failed: {error}"))
}

/// A running API with the proxy, a repository whose host is a bare repository
/// on disk, a task on its first commit, and an agent holding the task's lease.
struct World {
    _scratch: Scratch,
    pool: PgPool,
    http: reqwest::Client,
    base: String,
    upstream: PathBuf,
    work: PathBuf,
    repository_id: String,
    task_id: String,
    token: String,
    base_sha: String,
    identity: std::sync::Arc<TestIssuer>,
}

impl World {
    async fn new(pool: PgPool) -> Self {
        let scratch = Scratch::new();
        let upstream = scratch.0.join("upstream.git");
        let seed = scratch.0.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        ok(&scratch.0, &["init", "--bare", "--quiet", "upstream.git"]).await;
        ok(&seed, &["init", "--quiet", "--initial-branch", "main"]).await;
        std::fs::write(seed.join("README.md"), "hello\n").unwrap();
        ok(&seed, &["add", "README.md"]).await;
        ok(&seed, &["commit", "--quiet", "-m", "first"]).await;
        let base_sha = ok(&seed, &["rev-parse", "HEAD"]).await;
        let upstream_url = Url::from_file_path(&upstream).unwrap();
        ok(&seed, &["push", "--quiet", upstream_url.as_str(), "main"]).await;

        let cipher = SecretCipher::from_base64(ROOT_KEY, "test".to_owned()).unwrap();
        let identity = TestIssuer::new();
        identity.accept_operator_credential(OPERATOR_TOKEN);
        let mut settings = GitProxySettings::new(
            scratch.0.join("mirrors"),
            PathBuf::from(env!("CARGO_BIN_EXE_magentos-api")),
        );
        settings.allow_local_remotes = true;
        settings.fetch_interval = std::time::Duration::ZERO;
        let app = app_with_git_proxy(
            pool.clone(),
            cipher,
            BaseUrlPolicy::default(),
            identity.authenticator(),
            settings,
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'git-proxy')")
            .bind(Uuid::nil())
            .execute(&pool)
            .await
            .unwrap();
        let http = reqwest::Client::new();
        let mut world = Self {
            _scratch: scratch,
            pool,
            http,
            base,
            upstream: upstream.clone(),
            work: PathBuf::new(),
            repository_id: String::new(),
            task_id: String::new(),
            token: String::new(),
            base_sha: base_sha.clone(),
            identity,
        };
        let owner = json!({"owner_type": "organization", "owner_id": Uuid::nil()});
        let project = world
            .operator("/v1/projects", json!({"name": "alpha", "owner": owner}))
            .await;
        let connection = world
            .operator(
                "/v1/connections",
                json!({
                    "name": "github",
                    "owner": owner,
                    "provider": "github",
                    "auth_method": "personal_access_token",
                    "provider_config": {},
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
                    "git_remote_url": upstream_url.as_str(),
                    "default_ref": null,
                    "connection_id": connection["id"],
                }),
            )
            .await;
        let task = world
            .operator(
                "/v1/tasks",
                json!({"repository_id": repository["id"], "title": "t", "base_sha": base_sha}),
            )
            .await;
        let project_id = project["id"].as_str().unwrap();
        let agent = world
            .operator(
                &format!("/v1/projects/{project_id}/agents"),
                json!({"name": "holder"}),
            )
            .await;
        world.repository_id = repository["id"].as_str().unwrap().to_owned();
        world.task_id = task["id"].as_str().unwrap().to_owned();
        world.token = world.agent_key(&agent, project_id);
        let token = world.token.clone();
        let claimed = world
            .post(
                &token,
                &format!("/v1/tasks/{}/claim", world.task_id),
                json!({"requested_lease_seconds": 600}),
            )
            .await;
        assert_eq!(claimed.0, 200, "{}", claimed.1);

        world.work = world._scratch.0.join("work");
        let url = world.remote_with(&world.token);
        ok(&world._scratch.0, &["clone", "--quiet", &url, "work"]).await;
        world
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> (u16, Value) {
        let response = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(token)
            .header("Idempotency-Key", Uuid::new_v4().to_string())
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    /// A key the test identity service exchanges for `agent`'s access tokens.
    fn agent_key(&self, agent: &Value, project_id: &str) -> String {
        let key = format!("mag_{}", Uuid::new_v4().simple());
        self.identity.accept_agent_credential(
            &key,
            Uuid::parse_str(agent["id"].as_str().unwrap()).unwrap(),
            ProjectId(Uuid::parse_str(project_id).unwrap()),
        );
        key
    }

    async fn operator(&self, path: &str, body: Value) -> Value {
        let (status, value) = self.post(OPERATOR_TOKEN, path, body).await;
        assert!(status < 300, "{path}: {status} {value}");
        value
    }

    /// The proxy remote, with `token` as the Basic password.
    fn remote_with(&self, token: &str) -> String {
        let mut url = Url::parse(&format!("{}/git/{}.git", self.base, self.repository_id)).unwrap();
        url.set_username("agent").unwrap();
        url.set_password(Some(token)).unwrap();
        url.to_string()
    }

    fn branch(&self, epoch: i64) -> String {
        format!("magentos/{}-e{epoch}", self.task_id)
    }

    /// Commits a change to `file` in the working copy and returns the commit.
    async fn commit(&self, file: &str) -> String {
        std::fs::write(self.work.join(file), format!("{file}\n")).unwrap();
        ok(&self.work, &["add", file]).await;
        ok(&self.work, &["commit", "--quiet", "-m", file]).await;
        ok(&self.work, &["rev-parse", "HEAD"]).await
    }

    async fn push(&self, refspec: &str) -> Result<String, String> {
        git(
            &self.work,
            &[
                "push",
                "--porcelain",
                &self.remote_with(&self.token),
                refspec,
            ],
        )
        .await
    }

    /// Where `branch` points on the host, if it exists.
    async fn upstream_head(&self, branch: &str) -> Option<String> {
        git(
            &self.upstream,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )
        .await
        .ok()
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_clones_and_pushes_the_branch_of_its_lease(pool: PgPool) {
    let world = World::new(pool).await;
    assert_eq!(
        ok(&world.work, &["rev-parse", "HEAD"]).await,
        world.base_sha,
        "the clone is the host's main"
    );

    let first = world.commit("a.txt").await;
    let branch = world.branch(1);
    world
        .push(&format!("HEAD:refs/heads/{branch}"))
        .await
        .expect("the lease's branch is accepted");
    assert_eq!(world.upstream_head(&branch).await, Some(first.clone()));

    // A later run of the same lease replaces the branch.
    ok(
        &world.work,
        &["reset", "--quiet", "--hard", &world.base_sha],
    )
    .await;
    let replaced = world.commit("b.txt").await;
    world
        .push(&format!("+HEAD:refs/heads/{branch}"))
        .await
        .expect("a forced update of the lease's own branch is accepted");
    assert_eq!(world.upstream_head(&branch).await, Some(replaced));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_push_outside_the_lease_never_reaches_the_host(pool: PgPool) {
    let world = World::new(pool).await;
    world.commit("a.txt").await;
    let other_task = format!("magentos/{}-e1", Uuid::new_v4());

    for (refspec, reason) in [
        ("HEAD:refs/heads/main".to_owned(), "not a task branch"),
        ("HEAD:refs/heads/feature".to_owned(), "not a task branch"),
        (format!("HEAD:refs/heads/{}", world.branch(2)), "lease 2"),
        (
            format!("HEAD:refs/heads/{other_task}"),
            "not a task of this repository",
        ),
        ("HEAD:refs/tags/v1".to_owned(), "not a task branch"),
    ] {
        let error = world.push(&refspec).await.unwrap_err();
        assert!(error.contains(reason), "{refspec}: {error}");
    }
    assert_eq!(
        world.upstream_head("main").await,
        Some(world.base_sha.clone())
    );
    assert_eq!(world.upstream_head("feature").await, None);
    assert_eq!(world.upstream_head(&world.branch(2)).await, None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_pushed_commit_must_descend_from_the_task_base(pool: PgPool) {
    let world = World::new(pool).await;
    ok(
        &world.work,
        &["checkout", "--quiet", "--orphan", "unrelated"],
    )
    .await;
    world.commit("other.txt").await;
    let branch = world.branch(1);

    let error = world
        .push(&format!("HEAD:refs/heads/{branch}"))
        .await
        .unwrap_err();

    assert!(error.contains("does not descend"), "{error}");
    assert_eq!(world.upstream_head(&branch).await, None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_branch_cannot_be_deleted(pool: PgPool) {
    let world = World::new(pool).await;
    world.commit("a.txt").await;
    let branch = world.branch(1);
    world
        .push(&format!("HEAD:refs/heads/{branch}"))
        .await
        .unwrap();

    let error = world
        .push(&format!(":refs/heads/{branch}"))
        .await
        .unwrap_err();

    assert!(error.contains("cannot be deleted"), "{error}");
    assert!(world.upstream_head(&branch).await.is_some());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_push_after_the_lease_expired_is_refused(pool: PgPool) {
    let world = World::new(pool).await;
    world.commit("a.txt").await;
    sqlx::query("UPDATE leases SET expires_at = now() - interval '1 second'")
        .execute(&world.pool)
        .await
        .unwrap();
    let branch = world.branch(1);

    let error = world
        .push(&format!("HEAD:refs/heads/{branch}"))
        .await
        .unwrap_err();

    assert!(error.contains("expired"), "{error}");
    assert_eq!(world.upstream_head(&branch).await, None);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_proxy_authenticates_every_request(pool: PgPool) {
    let world = World::new(pool).await;
    let refs = format!(
        "{}/git/{}.git/info/refs?service=git-upload-pack",
        world.base, world.repository_id
    );
    let push_refs = format!(
        "{}/git/{}.git/info/refs?service=git-receive-pack",
        world.base, world.repository_id
    );

    let anonymous = world.http.get(&refs).send().await.unwrap();
    let wrong = world
        .http
        .get(&refs)
        .basic_auth("agent", Some("mag_notatoken"))
        .send()
        .await
        .unwrap();
    let operator_reads = world
        .http
        .get(&refs)
        .bearer_auth(OPERATOR_TOKEN)
        .send()
        .await
        .unwrap();
    let operator_pushes = world
        .http
        .get(&push_refs)
        .bearer_auth(OPERATOR_TOKEN)
        .send()
        .await
        .unwrap();
    let unknown = world
        .http
        .get(format!(
            "{}/git/{}.git/info/refs?service=git-upload-pack",
            world.base,
            Uuid::new_v4()
        ))
        .bearer_auth(&world.token)
        .send()
        .await
        .unwrap();

    assert_eq!(anonymous.status(), 401);
    assert_eq!(
        anonymous.headers()["www-authenticate"],
        "Basic realm=\"magentos\""
    );
    assert_eq!(wrong.status(), 401);
    assert_eq!(operator_reads.status(), 200);
    assert_eq!(
        operator_reads.headers()["content-type"],
        "application/x-git-upload-pack-advertisement"
    );
    assert_eq!(operator_pushes.status(), 403);
    assert_eq!(unknown.status(), 404);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_of_another_project_does_not_see_the_repository(pool: PgPool) {
    let world = World::new(pool).await;
    let owner = json!({"owner_type": "organization", "owner_id": Uuid::nil()});
    let project = world
        .operator("/v1/projects", json!({"name": "beta", "owner": owner}))
        .await;
    let agent = world
        .operator(
            &format!("/v1/projects/{}/agents", project["id"].as_str().unwrap()),
            json!({"name": "stranger"}),
        )
        .await;
    let stranger = &world.agent_key(&agent, project["id"].as_str().unwrap());

    let error = git(&world.work, &["ls-remote", &world.remote_with(stranger)])
        .await
        .unwrap_err();

    assert!(
        error.contains("404") || error.contains("not found"),
        "{error}"
    );
}
