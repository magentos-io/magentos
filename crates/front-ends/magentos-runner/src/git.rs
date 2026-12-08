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
        Ok(Worktree {
            path: path.to_owned(),
            branch: branch.to_owned(),
        })
    }

    /// Removes a worktree and, when `delete_branch`, its local branch.
    pub async fn remove_worktree(
        &self,
        worktree: &Worktree,
        delete_branch: bool,
    ) -> Result<(), GitError> {
        let _guard = self.lock.lock().await;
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
        credential: &GitCredential,
    ) -> Result<String, GitError> {
        let head = worktree.head().await?;
        let _guard = self.lock.lock().await;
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

/// One task's worktree.
#[derive(Clone, Debug)]
pub struct Worktree {
    /// Where it is.
    pub path: PathBuf,
    /// The branch checked out in it.
    pub branch: String,
}

impl Worktree {
    /// The commit checked out.
    pub async fn head(&self) -> Result<String, GitError> {
        Ok(git(&self.path, &["rev-parse", "HEAD"])
            .await?
            .trim()
            .to_owned())
    }

    /// A digest of the uncommitted changes, which moves whenever a file is
    /// edited, created, or deleted.
    pub async fn change_digest(&self) -> Result<u64, GitError> {
        let diff = git(&self.path, &["diff", "HEAD", "--no-ext-diff", "--binary"]).await?;
        let untracked = git(
            &self.path,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )
        .await?;
        let mut hasher = DefaultHasher::new();
        diff.hash(&mut hasher);
        untracked.hash(&mut hasher);
        Ok(hasher.finish())
    }

    /// Whether anything is left uncommitted.
    pub async fn is_dirty(&self) -> Result<bool, GitError> {
        Ok(!git(&self.path, &["status", "--porcelain"])
            .await?
            .trim()
            .is_empty())
    }

    /// Commits everything left, with `message`. Without `hooks`, the
    /// repository's commit hooks do not run: they depend on what is installed
    /// on the host (a virtualenv, a Windows path, a shell), so the runner's own
    /// commits rely on the `[[checks]]` it runs itself instead.
    pub async fn commit_all(&self, message: &str, hooks: bool) -> Result<(), GitError> {
        git(&self.path, &["add", "--all"]).await?;
        let mut args = vec!["commit", "--quiet"];
        if !hooks {
            args.push("--no-verify");
        }
        args.extend(["--message", message]);
        git(&self.path, &args).await?;
        Ok(())
    }

    /// How many commits the head has beyond `base`.
    pub async fn commits_since(&self, base: &str) -> Result<u32, GitError> {
        let count = git(
            &self.path,
            &["rev-list", "--count", &format!("{base}..HEAD")],
        )
        .await?;
        Ok(count.trim().parse().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let worktree = Worktree {
            path: work.clone(),
            branch: "main".to_owned(),
        };
        std::fs::write(work.join("a.txt"), "a").unwrap();

        assert!(worktree.commit_all("with hooks", true).await.is_err());
        worktree.commit_all("without hooks", false).await.unwrap();
        assert_eq!(run(&work, &["log", "-1", "--format=%s"]), "without hooks");
        let _ = std::fs::remove_dir_all(work);
    }
}
