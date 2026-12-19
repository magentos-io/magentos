//! The Git commands of the runner: one bare repository per cached repository,
//! shared by every session, and one worktree per task.
//!
//! Operations that write the repository's shared state (fetch, worktree add
//! and remove, branch deletion, push) take one lock, so parallel sessions never
//! fight over `.git` lock files. Commands inside one worktree do not.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Stdio,
};

use thiserror::Error;

use crate::executor::Container;
use tokio::{process::Command, sync::Mutex};

/// A Git command that failed.
#[derive(Debug, Error)]
pub enum GitError {
    /// Git could not be started.
    #[error("cannot run git: {0}")]
    Spawn(#[from] std::io::Error),
    /// Git ran and refused.
    #[error("git {args} failed: {message}")]
    Failed {
        /// The arguments, for the message.
        args: String,
        /// What Git printed on its standard error.
        message: String,
    },
}

/// The agent token a fetch or push presents to the Magentos Git proxy.
///
/// Each session pushes with the token of the agent that holds its lease, so
/// the token travels with the command, through the environment: never in the
/// command line, which other users can read, nor in `.git/config`.
///
/// The harnesses can write the shared `.git`, so a command carrying a token
/// runs no hook and no fsmonitor, which would inherit that environment, and
/// sends the header to the proxy URL only, so a `url.*.insteadOf` cannot
/// redirect it elsewhere. A harness running as the same user can still read
/// the agent files themselves: only separate users or containers isolate
/// sessions from one another.
#[derive(Clone)]
pub struct GitCredential {
    proxy_url: String,
    token: String,
}

impl GitCredential {
    /// The token of an agent, for the Git proxy remote `proxy_url`.
    pub fn agent_token(proxy_url: &str, token: &str) -> Self {
        Self {
            proxy_url: proxy_url.trim().to_owned(),
            token: token.trim().to_owned(),
        }
    }

    /// The proxy remote the token is for, which a command carrying it fetches
    /// from and pushes to.
    pub fn proxy_url(&self) -> &str {
        &self.proxy_url
    }

    fn apply(&self, command: &mut Command) {
        let settings = [
            (
                format!("http.{}.extraHeader", self.proxy_url),
                format!("Authorization: Bearer {}", self.token),
            ),
            // Not a directory, so no hook is found.
            ("core.hooksPath".to_owned(), "/dev/null".to_owned()),
            ("core.fsmonitor".to_owned(), "false".to_owned()),
        ];
        command.env("GIT_CONFIG_COUNT", settings.len().to_string());
        for (index, (key, value)) in settings.into_iter().enumerate() {
            command
                .env(format!("GIT_CONFIG_KEY_{index}"), key)
                .env(format!("GIT_CONFIG_VALUE_{index}"), value);
        }
    }
}

impl std::fmt::Debug for GitCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("GitCredential(<redacted>)")
    }
}

/// Runs `git args` in `dir` and returns its standard output.
pub async fn git(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    git_as(dir, args, None).await
}

/// [`git`], presenting `credential` to the remote when there is one.
pub async fn git_as(
    dir: &Path,
    args: &[&str],
    credential: Option<&GitCredential>,
) -> Result<String, GitError> {
    let mut command = Command::new("git");
    if let Some(credential) = credential {
        credential.apply(&mut command);
    }
    run(command, dir, args).await
}

async fn run(mut command: Command, dir: &Path, args: &[&str]) -> Result<String, GitError> {
    let output = command
        .arg("-C")
        .arg(dir)
        .args(args)
        // A push or fetch must fail rather than wait for a password.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(GitError::Failed {
        args: args.join(" "),
        message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

/// Who the commits of a task are by: what the machine's Git configuration
/// says, or the agent when it says nothing, as on a fresh runner machine or in
/// a task's container.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Identity {
    variables: [(&'static str, String); 4],
}

impl Identity {
    /// The identity of commits in the repository at `dir`, falling back to
    /// `name` and `email`.
    pub async fn resolve(dir: &Path, name: &str, email: &str) -> Self {
        let mut configured = std::collections::HashMap::new();
        for key in [
            "user.name",
            "user.email",
            "author.name",
            "author.email",
            "committer.name",
            "committer.email",
        ] {
            if let Ok(value) = git(dir, &["config", "--get", key]).await {
                configured.insert(key, value.trim().to_owned());
            }
        }
        Self::choose(
            |variable| std::env::var(variable).ok(),
            |key| configured.get(key).cloned(),
            name,
            email,
        )
    }

    /// Each variable as Git would choose it: the environment, then the
    /// configuration of the role, then `user.*`, and the fallback last.
    fn choose(
        environment: impl Fn(&str) -> Option<String>,
        configured: impl Fn(&str) -> Option<String>,
        name: &str,
        email: &str,
    ) -> Self {
        let pick = |variable: &str, role: &str, user: &str, fallback: &str| {
            let given = |value: Option<String>| value.filter(|value| !value.trim().is_empty());
            given(environment(variable))
                .or_else(|| given(configured(role)))
                .or_else(|| given(configured(user)))
                .unwrap_or_else(|| fallback.to_owned())
        };
        let variable = |variable: &'static str, role: &str, user: &str, fallback: &str| {
            (variable, pick(variable, role, user, fallback))
        };
        Self {
            variables: [
                variable("GIT_AUTHOR_NAME", "author.name", "user.name", name),
                variable("GIT_AUTHOR_EMAIL", "author.email", "user.email", email),
                variable("GIT_COMMITTER_NAME", "committer.name", "user.name", name),
                variable(
                    "GIT_COMMITTER_EMAIL",
                    "committer.email",
                    "user.email",
                    email,
                ),
            ],
        }
    }

    /// The variables that make Git commit as this identity.
    pub fn variables(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.variables
            .iter()
            .map(|(variable, value)| (*variable, value.as_str()))
    }
}

/// File of a cache holding when a task last used it.
const LAST_USED_FILE: &str = "magentos-last-used";

/// A bare repository of the cache. It has no remote of its own: every fetch
/// and push goes to the URL of the credential it presents.
pub struct GitRepo {
    root: PathBuf,
    lock: Mutex<()>,
}

impl GitRepo {
    /// The repository at `root`, which [`GitRepo::sync`] creates.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            lock: Mutex::new(()),
        }
    }

    /// Where the repository is.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Makes the directory a bare repository when it is not one, then fetches
    /// the remote's default branch and returns the commit it points at.
    pub async fn sync(&self, credential: &GitCredential) -> Result<String, GitError> {
        let _guard = self.lock.lock().await;
        if !self.root.join("HEAD").is_file() {
            tokio::fs::create_dir_all(&self.root).await?;
            git(&self.root, &["init", "--quiet", "--bare"]).await?;
        }
        self.touch().await?;
        git_as(
            &self.root,
            &["fetch", "--quiet", credential.proxy_url(), "HEAD"],
            Some(credential),
        )
        .await?;
        Ok(git(&self.root, &["rev-parse", "FETCH_HEAD^{commit}"])
            .await?
            .trim()
            .to_owned())
    }

    /// Notes that the repository is in use now.
    async fn touch(&self) -> Result<(), GitError> {
        tokio::fs::write(
            self.root.join(LAST_USED_FILE),
            chrono::Utc::now().to_rfc3339(),
        )
        .await?;
        Ok(())
    }

    /// How long ago a task last used the repository. One that does not say,
    /// cloned by an earlier runner, counts from now.
    pub async fn idle_for(&self) -> Result<std::time::Duration, GitError> {
        let noted = tokio::fs::read_to_string(self.root.join(LAST_USED_FILE))
            .await
            .ok()
            .and_then(|text| chrono::DateTime::parse_from_rfc3339(text.trim()).ok());
        let Some(at) = noted else {
            self.touch().await?;
            return Ok(std::time::Duration::ZERO);
        };
        Ok((chrono::Utc::now() - at.to_utc())
            .to_std()
            .unwrap_or_default())
    }

    /// Whether deleting the repository would lose work: a worktree with
    /// uncommitted changes, or a commit no branch of the remote has.
    pub async fn holds_unpushed_work(&self, credential: &GitCredential) -> Result<bool, GitError> {
        let _guard = self.lock.lock().await;
        git_as(
            &self.root,
            &[
                "fetch",
                "--quiet",
                "--prune",
                credential.proxy_url(),
                "+refs/heads/*:refs/remotes/magentos/*",
            ],
            Some(credential),
        )
        .await?;
        let listed = git(&self.root, &["worktree", "list", "--porcelain"]).await?;
        let mut heads = Vec::new();
        for entry in listed.split("\n\n") {
            let field = |name: &str| entry.lines().find_map(|line| line.strip_prefix(name));
            let (Some(path), Some(head)) = (field("worktree "), field("HEAD ")) else {
                // The bare repository itself.
                continue;
            };
            let path = Path::new(path);
            if path.exists()
                && !git(path, &["status", "--porcelain"])
                    .await?
                    .trim()
                    .is_empty()
            {
                return Ok(true);
            }
            heads.push(head.to_owned());
        }
        let mut args = vec!["rev-list", "--count", "--all"];
        args.extend(heads.iter().map(String::as_str));
        args.extend(["--not", "--remotes=magentos"]);
        Ok(git(&self.root, &args).await?.trim() != "0")
    }

    /// Whether the repository holds commit `sha`.
    pub async fn has_commit(&self, sha: &str) -> bool {
        git(
            &self.root,
            &["cat-file", "-e", &format!("{sha}^{{commit}}")],
        )
        .await
        .is_ok()
    }

    /// Fetches commit `sha`, or, when the remote refuses to serve a commit by
    /// its ID, every branch of the remote.
    pub async fn fetch_commit(
        &self,
        sha: &str,
        credential: &GitCredential,
    ) -> Result<(), GitError> {
        if self.has_commit(sha).await {
            return Ok(());
        }
        let remote = credential.proxy_url();
        let _guard = self.lock.lock().await;
        if git_as(
            &self.root,
            &["fetch", "--quiet", remote, sha],
            Some(credential),
        )
        .await
        .is_err()
        {
            git_as(
                &self.root,
                &[
                    "fetch",
                    "--quiet",
                    remote,
                    "+refs/heads/*:refs/remotes/magentos/*",
                ],
                Some(credential),
            )
            .await?;
        }
        if self.has_commit(sha).await {
            Ok(())
        } else {
            Err(GitError::Failed {
                args: format!("fetch {remote} {sha}"),
                message: "the remote does not have this commit".to_owned(),
            })
        }
    }

    /// The paths of the files of commit `sha`, for detecting languages
    /// without a checkout.
    pub async fn tree_paths(&self, sha: &str) -> Result<Vec<String>, GitError> {
        let listing = git(&self.root, &["ls-tree", "-r", "--name-only", "-z", sha]).await?;
        Ok(listing
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// Writes the files at the top of commit `sha`, the small ones, into
    /// `destination` on the host: what checks are chosen from, without a
    /// checkout.
    pub async fn snapshot_top(&self, sha: &str, destination: &Path) -> Result<(), GitError> {
        const LARGEST: u64 = 512 * 1024;
        tokio::fs::create_dir_all(destination).await?;
        let listing = git(&self.root, &["ls-tree", "-l", "-z", sha]).await?;
        for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
            let Some((meta, name)) = entry.split_once('\t') else {
                continue;
            };
            let fields: Vec<&str> = meta.split_whitespace().collect();
            let [_, "blob", object, size] = fields[..] else {
                continue;
            };
            if size.parse::<u64>().is_ok_and(|size| size > LARGEST) {
                tokio::fs::write(destination.join(name), b"").await?;
                continue;
            }
            let body = git(&self.root, &["cat-file", "blob", object]).await?;
            tokio::fs::write(destination.join(name), body).await?;
        }
        Ok(())
    }

    /// Creates a worktree at `path` on a new branch `branch` at `start`,
    /// replacing what a crashed run left there.
    pub async fn add_worktree(
        &self,
        path: &Path,
        branch: &str,
        start: &str,
    ) -> Result<Worktree, GitError> {
        let _guard = self.lock.lock().await;
        let target = path.to_string_lossy();
        if path.exists() {
            // A worktree left by a crashed run; its branch was pushed if it
            // carried anything.
            let _ = git(&self.root, &["worktree", "remove", "--force", &target]).await;
        }
        let _ = git(&self.root, &["worktree", "prune"]).await;
        git(
            &self.root,
            &["worktree", "add", "--quiet", "-B", branch, &target, start],
        )
        .await?;
        Ok(Worktree::at(path.to_owned(), branch.to_owned()))
    }

    /// Removes a worktree and, when `delete_branch`, its local branch.
    pub async fn remove_worktree(
        &self,
        worktree: &Worktree,
        delete_branch: bool,
    ) -> Result<(), GitError> {
        let _guard = self.lock.lock().await;
        if worktree.remote {
            // The clone goes with the container's volume; only the branch the
            // bundle created in the cache is left.
            if delete_branch {
                let _ = git(&self.root, &["branch", "--quiet", "-D", &worktree.branch]).await;
            }
            return Ok(());
        }
        git(
            &self.root,
            &[
                "worktree",
                "remove",
                "--force",
                &worktree.path.to_string_lossy(),
            ],
        )
        .await?;
        if delete_branch {
            git(&self.root, &["branch", "--quiet", "-D", &worktree.branch]).await?;
        }
        Ok(())
    }

    /// Pushes the worktree's head to its branch on the remote. The branch
    /// belongs to one lease, so the push replaces what an earlier run of the
    /// same lease pushed; only the agent holding that lease may push it.
    pub async fn push(
        &self,
        worktree: &Worktree,
        base: &str,
        credential: &GitCredential,
    ) -> Result<String, GitError> {
        let head = worktree.head().await?;
        let _guard = self.lock.lock().await;
        if let Some(container) = worktree.container().filter(|_| worktree.remote) {
            // The container has no network and no credential: its commits
            // come out as a bundle, into the cache, and the push is the
            // host's.
            let bundle = std::env::temp_dir().join(format!(
                "magentos-{}.bundle",
                head.chars().take(12).collect::<String>()
            ));
            container
                .bundle(base, &bundle)
                .await
                .map_err(|message| GitError::Failed {
                    args: "bundle".to_owned(),
                    message,
                })?;
            let branch = format!("refs/heads/{}", worktree.branch);
            let fetched = git(
                &self.root,
                &[
                    "fetch",
                    "--quiet",
                    &bundle.to_string_lossy(),
                    &format!("+HEAD:{branch}"),
                ],
            )
            .await;
            let _ = tokio::fs::remove_file(&bundle).await;
            fetched?;
            git_as(
                &self.root,
                &[
                    "push",
                    "--quiet",
                    "--force",
                    credential.proxy_url(),
                    &format!("{branch}:{branch}"),
                ],
                Some(credential),
            )
            .await?;
            return Ok(head);
        }
        git_as(
            &worktree.path,
            &[
                "push",
                "--quiet",
                "--force",
                credential.proxy_url(),
                &format!("HEAD:refs/heads/{}", worktree.branch),
            ],
            Some(credential),
        )
        .await?;
        Ok(head)
    }
}

/// One task's worktree: on the host, or a clone in the task's container,
/// which is reached through `docker exec` once the container is attached.
#[derive(Clone, Debug)]
pub struct Worktree {
    /// Where it is: a host path, or [`crate::executor::WORKSPACE`] in the
    /// container.
    pub path: PathBuf,
    /// The branch checked out in it.
    pub branch: String,
    /// The container holding the clone, when it is not on the host.
    container: std::sync::Arc<std::sync::Mutex<Option<Container>>>,
    /// Whether the clone is made in a container.
    remote: bool,
}

impl Worktree {
    /// A worktree on the host.
    pub fn at(path: PathBuf, branch: String) -> Self {
        Self {
            path,
            branch,
            container: Default::default(),
            remote: false,
        }
    }

    /// A clone that its container will make: nothing of it is on the host.
    pub fn in_container(branch: String) -> Self {
        Self {
            path: PathBuf::from(crate::executor::WORKSPACE),
            branch,
            container: Default::default(),
            remote: true,
        }
    }

    /// Whether the clone lives in the container.
    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// Says which container holds the clone.
    pub fn attach(&self, container: Container) {
        *self
            .container
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(container);
    }

    /// The attached container.
    pub fn container(&self) -> Option<Container> {
        self.container
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// `git args` in the worktree, wherever it is.
    async fn git(&self, args: &[&str]) -> Result<String, GitError> {
        self.git_with(args, &[]).await
    }

    async fn git_with(&self, args: &[&str], env: &[(String, String)]) -> Result<String, GitError> {
        if !self.remote {
            return git(&self.path, args).await;
        }
        let container = self.container().ok_or_else(|| GitError::Failed {
            args: args.join(" "),
            message: "the task's container is not running".to_owned(),
        })?;
        container
            .run(&self.path.to_string_lossy(), env, "git", args)
            .await
            .map_err(|message| GitError::Failed {
                args: args.join(" "),
                message,
            })
    }

    /// The commit checked out.
    pub async fn head(&self) -> Result<String, GitError> {
        Ok(self.git(&["rev-parse", "HEAD"]).await?.trim().to_owned())
    }

    /// A digest of the uncommitted changes, which moves whenever a file is
    /// edited, created, or deleted.
    pub async fn change_digest(&self) -> Result<u64, GitError> {
        let diff = self
            .git(&["diff", "HEAD", "--no-ext-diff", "--binary"])
            .await?;
        let untracked = self
            .git(&["ls-files", "--others", "--exclude-standard", "-z"])
            .await?;
        let mut hasher = DefaultHasher::new();
        diff.hash(&mut hasher);
        untracked.hash(&mut hasher);
        Ok(hasher.finish())
    }

    /// Whether anything is left uncommitted.
    pub async fn is_dirty(&self) -> Result<bool, GitError> {
        Ok(!self
            .git(&["status", "--porcelain"])
            .await?
            .trim()
            .is_empty())
    }

    /// Commits everything left, with `message`. Without `hooks`, the
    /// repository's commit hooks do not run: they depend on what is installed
    /// on the host (a virtualenv, a Windows path, a shell), so the runner's own
    /// commits rely on the `[[checks]]` it runs itself instead.
    pub async fn commit_all(
        &self,
        message: &str,
        hooks: bool,
        identity: &Identity,
    ) -> Result<(), GitError> {
        self.git(&["add", "--all"]).await?;
        let mut args = vec!["commit", "--quiet"];
        if !hooks {
            args.push("--no-verify");
        }
        args.extend(["--message", message]);
        if self.remote {
            let env: Vec<(String, String)> = identity
                .variables()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect();
            self.git_with(&args, &env).await?;
            return Ok(());
        }
        let mut command = Command::new("git");
        command.envs(identity.variables());
        run(command, &self.path, &args).await?;
        Ok(())
    }

    /// What the commits beyond `base` add: the lines they introduce and their
    /// messages, which is what a push would publish. Lines they remove or
    /// leave alone are not included, so a value already in the repository
    /// does not count.
    pub async fn added_text_since(&self, base: &str) -> Result<String, GitError> {
        let range = format!("{base}..HEAD");
        let messages = self.git(&["log", "--format=%B", &range]).await?;
        let diff = self
            .git(&["diff", "--no-color", "--unified=0", &range])
            .await?;
        let added = diff
            .lines()
            .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
            .map(|line| &line[1..]);
        let mut text = messages;
        for line in added {
            text.push('\n');
            text.push_str(line);
        }
        Ok(text)
    }

    /// How big the work is since `base`, committed or not: the files it
    /// touches, the lines it adds and removes, and the top-level directories
    /// it spreads over. Untracked files count as files and as one line each
    /// of their size, so a harness that forgot `git add` is still measured.
    pub async fn diff_stats(&self, base: &str) -> Result<DiffStats, GitError> {
        let numstat = self.git(&["diff", "--numstat", base]).await?;
        let untracked = self
            .git(&["ls-files", "--others", "--exclude-standard"])
            .await?;
        Ok(DiffStats::from_git(&numstat, &untracked))
    }

    /// How many commits the head has beyond `base`.
    pub async fn commits_since(&self, base: &str) -> Result<u32, GitError> {
        let count = self
            .git(&["rev-list", "--count", &format!("{base}..HEAD")])
            .await?;
        Ok(count.trim().parse().unwrap_or(0))
    }
}

/// How big a piece of work is: what decides that it should be split.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DiffStats {
    /// Files touched.
    pub files: u32,
    /// Lines added and removed.
    pub lines: u32,
    /// Top-level directories the files are in; a file at the root counts as
    /// one directory, `.`.
    pub top_level_dirs: u32,
}

impl DiffStats {
    /// Reads `git diff --numstat` and the untracked paths.
    pub fn from_git(numstat: &str, untracked: &str) -> Self {
        let mut files = 0u32;
        let mut lines = 0u32;
        let mut dirs = std::collections::BTreeSet::new();
        let mut top = |path: &str| {
            let dir = path.split_once('/').map_or(".", |(dir, _)| dir);
            dirs.insert(dir.to_owned());
        };
        for row in numstat.lines() {
            let mut parts = row.splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            files += 1;
            // Binary files show `-`: they count as a file, not as lines.
            lines += added.parse::<u32>().unwrap_or(0) + removed.parse::<u32>().unwrap_or(0);
            top(path);
        }
        for path in untracked.lines().filter(|line| !line.is_empty()) {
            files += 1;
            lines += 1;
            top(path);
        }
        Self {
            files,
            lines,
            top_level_dirs: u32::try_from(dirs.len()).unwrap_or(u32::MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_stats_count_files_lines_and_top_level_directories() {
        let stats = DiffStats::from_git(
            "10\t2\tsrc/a.rs\n3\t0\tsrc/b/c.rs\n-\t-\tassets/logo.png\n1\t1\tREADME.md\n",
            "docs/new.md\n",
        );
        assert_eq!(stats.files, 5);
        assert_eq!(stats.lines, 10 + 2 + 3 + 1 + 1 + 1);
        assert_eq!(stats.top_level_dirs, 4);
        assert_eq!(DiffStats::from_git("", ""), DiffStats::default());
    }

    #[test]
    fn a_credential_is_redacted_and_travels_in_the_environment() {
        let proxy = "http://127.0.0.1:8080/git/00000000-0000-0000-0000-000000000000.git";
        let credential = GitCredential::agent_token(proxy, " mag_secret\n");
        let mut command = Command::new("git");
        credential.apply(&mut command);

        assert!(!format!("{credential:?}").contains("mag_secret"));
        let std = command.as_std();
        assert_eq!(std.get_args().count(), 0, "nothing in the command line");
        let env = |name: &str| {
            std.get_envs()
                .find(|(key, _)| *key == name)
                .and_then(|(_, value)| value)
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap()
        };
        assert_eq!(env("GIT_CONFIG_COUNT"), "3");
        assert_eq!(env("GIT_CONFIG_KEY_0"), format!("http.{proxy}.extraHeader"));
        assert_eq!(
            env("GIT_CONFIG_VALUE_0"),
            "Authorization: Bearer mag_secret"
        );
        assert_eq!(env("GIT_CONFIG_KEY_1"), "core.hooksPath");
        assert_eq!(env("GIT_CONFIG_KEY_2"), "core.fsmonitor");
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[tokio::test]
    async fn a_base_commit_off_the_default_branch_is_fetched() {
        let root = std::env::temp_dir().join(format!("magentos-git-{}", uuid::Uuid::new_v4()));
        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "--quiet", "-b", "main"]);
        run(&origin, &["config", "user.name", "Runner Test"]);
        run(&origin, &["config", "user.email", "runner@example.com"]);
        run(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "one"],
        );
        run(&origin, &["switch", "--quiet", "-c", "release"]);
        run(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "two"],
        );
        let base = run(&origin, &["rev-parse", "HEAD"]);
        run(&origin, &["switch", "--quiet", "main"]);
        // As the proxy: it serves no commit by its ID.
        run(
            &origin,
            &["config", "uploadpack.allowAnySHA1InWant", "false"],
        );
        let credential =
            GitCredential::agent_token(&format!("file://{}", origin.display()), "mag_secret");
        let repo = GitRepo::new(root.join("cache.git"));
        repo.sync(&credential).await.unwrap();
        assert!(!repo.has_commit(&base).await);

        repo.fetch_commit(&base, &credential).await.unwrap();

        assert!(repo.has_commit(&base).await);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn the_runners_commit_skips_a_broken_hook_unless_asked() {
        let work = std::env::temp_dir().join(format!("magentos-hook-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work).unwrap();
        run(&work, &["init", "--quiet"]);
        run(&work, &["config", "user.name", "Runner Test"]);
        run(&work, &["config", "user.email", "runner@example.com"]);
        let hook = work.join(".git").join("hooks").join("pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho broken >&2\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let worktree = Worktree::at(work.clone(), "main".to_owned());
        std::fs::write(work.join("a.txt"), "a").unwrap();

        let identity = Identity::resolve(&work, "agent", "agent@example.com").await;
        assert!(
            worktree
                .commit_all("with hooks", true, &identity)
                .await
                .is_err()
        );
        worktree
            .commit_all("without hooks", false, &identity)
            .await
            .unwrap();
        assert_eq!(run(&work, &["log", "-1", "--format=%s"]), "without hooks");
        let _ = std::fs::remove_dir_all(work);
    }

    #[test]
    fn a_machine_without_a_git_identity_commits_as_the_agent() {
        let none = |_: &str| None;
        let bare = Identity::choose(none, none, "claude-1", "a@agents.magentos.invalid");
        assert_eq!(
            bare.variables().map(|(_, value)| value).collect::<Vec<_>>(),
            [
                "claude-1",
                "a@agents.magentos.invalid",
                "claude-1",
                "a@agents.magentos.invalid"
            ]
        );

        let configured = |key: &str| match key {
            "user.name" => Some("Dev".to_owned()),
            "user.email" => Some("dev@example.com".to_owned()),
            "committer.name" => Some("Bot".to_owned()),
            _ => None,
        };
        let environment =
            |variable: &str| (variable == "GIT_AUTHOR_NAME").then(|| "Env".to_owned());
        let kept = Identity::choose(environment, configured, "claude-1", "a@x.invalid");
        assert_eq!(
            kept.variables().map(|(_, value)| value).collect::<Vec<_>>(),
            ["Env", "dev@example.com", "Bot", "dev@example.com"]
        );
    }
}
