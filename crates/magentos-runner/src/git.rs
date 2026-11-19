//! The Git commands of the runner: the working copy's repository, shared by
//! every session, and one worktree per task.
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

/// The repository of the working copy the runner was started in.
pub struct GitRepo {
    root: PathBuf,
    remote: String,
    lock: Mutex<()>,
}

impl GitRepo {
    /// The repository at `root`, pushing to and fetching from `remote`, the
    /// name of a remote or a URL.
    pub fn new(root: PathBuf, remote: String) -> Self {
        Self {
            root,
            remote,
            lock: Mutex::new(()),
        }
    }

    /// The working copy's root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The remote's name.
    pub fn remote(&self) -> &str {
        &self.remote
    }

    /// Where a command presenting `credential` goes: the proxy remote the
    /// credential is for, so its token never reaches another host, or else
    /// the repository's own remote.
    fn remote_for<'a>(&'a self, credential: Option<&'a GitCredential>) -> &'a str {
        credential.map_or(self.remote.as_str(), GitCredential::proxy_url)
    }

    /// The remote's URL.
    pub async fn remote_url(&self) -> Result<String, GitError> {
        if self.remote.contains("://") {
            return Ok(self.remote.clone());
        }
        Ok(git(&self.root, &["remote", "get-url", &self.remote])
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

    /// Fetches commit `sha`, or, when the host refuses to serve a commit by
    /// its ID, every branch of the remote. With `credential`, the session's
    /// agent token, it fetches from the Magentos Git proxy instead.
    pub async fn fetch_commit(
        &self,
        sha: &str,
        credential: Option<&GitCredential>,
    ) -> Result<(), GitError> {
        if self.has_commit(sha).await {
            return Ok(());
        }
        let remote = self.remote_for(credential);
        let _guard = self.lock.lock().await;
        if git_as(&self.root, &["fetch", "--quiet", remote, sha], credential)
            .await
            .is_err()
        {
            git_as(&self.root, &["fetch", "--quiet", remote], credential).await?;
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

    /// Fetches branch `branch` of the remote and returns the commit it points at.
    pub async fn fetch_branch(
        &self,
        branch: &str,
        credential: Option<&GitCredential>,
    ) -> Result<String, GitError> {
        let remote = self.remote_for(credential);
        let _guard = self.lock.lock().await;
        git_as(
            &self.root,
            &["fetch", "--quiet", remote, branch],
            credential,
        )
        .await?;
        Ok(git(&self.root, &["rev-parse", "FETCH_HEAD"])
            .await?
            .trim()
            .to_owned())
    }

    /// Whether `ancestor` is an ancestor of, or the same as, `commit`.
    pub async fn is_ancestor(&self, ancestor: &str, commit: &str) -> bool {
        git(
            &self.root,
            &["merge-base", "--is-ancestor", ancestor, commit],
        )
        .await
        .is_ok()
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
    /// same lease pushed. With `credential`, the token of the agent holding
    /// that lease, the only one allowed to push it, it pushes to the Magentos
    /// Git proxy instead.
    pub async fn push(
        &self,
        worktree: &Worktree,
        credential: Option<&GitCredential>,
    ) -> Result<String, GitError> {
        let head = worktree.head().await?;
        let remote = self.remote_for(credential);
        let _guard = self.lock.lock().await;
        git_as(
            &worktree.path,
            &[
                "push",
                "--quiet",
                "--force",
                remote,
                &format!("HEAD:refs/heads/{}", worktree.branch),
            ],
            credential,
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

/// Whether two remote URLs name the same repository: `https://host/a/b.git`,
/// `ssh://git@host/a/b`, and `git@host:a/b.git` all do.
pub fn same_repository(left: &str, right: &str) -> bool {
    normalize_remote(left) == normalize_remote(right)
}

fn normalize_remote(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let rest = match url.split_once("://") {
        Some((_, rest)) => rest.to_owned(),
        // `git@host:path`, scp-like syntax.
        None => url.replacen(':', "/", 1),
    };
    let rest = rest
        .rsplit_once('@')
        .map_or(rest.as_str(), |(_, host)| host);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.split(':').next().unwrap_or(host);
    format!("{}/{path}", host.to_ascii_lowercase())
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
    async fn a_credential_sends_the_command_to_its_proxy_not_the_remote() {
        let root = std::env::temp_dir().join(format!("magentos-git-{}", uuid::Uuid::new_v4()));
        let origin = root.join("origin.git");
        let proxy = root.join("proxy.git");
        let work = root.join("work");
        for bare in [&origin, &proxy] {
            std::fs::create_dir_all(bare).unwrap();
            run(bare, &["init", "--quiet", "--bare"]);
        }
        std::fs::create_dir_all(&work).unwrap();
        run(&work, &["init", "--quiet"]);
        run(&work, &["config", "user.name", "Runner Test"]);
        run(&work, &["config", "user.email", "runner@example.com"]);
        run(
            &work,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        run(
            &work,
            &["commit", "--quiet", "--allow-empty", "-m", "Start"],
        );
        let worktree = Worktree {
            path: work.clone(),
            branch: "magentos/task-e1".to_owned(),
        };
        let repo = GitRepo::new(work.clone(), "origin".to_owned());
        let credential = GitCredential::agent_token(&proxy.to_string_lossy(), "mag_secret");

        let pushed = repo.push(&worktree, Some(&credential)).await.unwrap();

        assert_eq!(run(&proxy, &["rev-parse", "magentos/task-e1"]), pushed);
        assert!(run(&origin, &["branch", "--list"]).is_empty());
        repo.push(&worktree, None).await.unwrap();
        assert_eq!(run(&origin, &["rev-parse", "magentos/task-e1"]), pushed);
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

    #[test]
    fn remote_urls_of_one_repository_match() {
        for other in [
            "https://github.com/acme/app",
            "https://github.com/acme/app.git/",
            "git@github.com:acme/app.git",
            "ssh://git@GitHub.com/acme/app.git",
            "https://user:token@github.com/acme/app.git",
            "ssh://git@github.com:22/acme/app.git",
        ] {
            assert!(
                same_repository("https://github.com/acme/app.git", other),
                "{other}"
            );
        }
        assert!(!same_repository(
            "https://github.com/acme/app.git",
            "https://github.com/acme/web.git"
        ));
        assert!(!same_repository(
            "https://github.com/acme/app.git",
            "https://gitlab.com/acme/app.git"
        ));
    }
}
