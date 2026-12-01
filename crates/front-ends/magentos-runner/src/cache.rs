//! A runner without a working copy: `magentos run --repository <id>` keeps
//! a bare clone of the repository in a cache directory, fetched only through
//! the Magentos Git proxy with an agent's token, and reads `.magentos.toml`
//! from the repository's default branch.
//!
//! The cache directory is the bare repository itself: the worktrees and the
//! sessions' records go under its `.magentos/`, as they would in a working
//! copy, and Git ignores them. No Git host credential is needed, and nothing
//! a task branch holds is ever read as configuration: a harness could write
//! that branch, the default branch it cannot.

use std::path::{Path, PathBuf};

use magentos_contracts::RepositoryId;

use crate::git::{GitCredential, GitError, git, git_as};

/// The cache directory of `repository`:
/// `$XDG_CACHE_HOME/magentos/runner/<id>.git`, or
/// `~/.cache/magentos/runner/<id>.git`.
pub fn default_dir(repository: RepositoryId) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))?;
    Some(
        base.join("magentos")
            .join("runner")
            .join(format!("{}.git", repository.0)),
    )
}

/// Makes `dir` a bare repository when it is not one, then fetches the
/// remote's default branch through `credential`'s proxy remote and returns
/// the commit it points at.
pub async fn prepare(dir: &Path, credential: &GitCredential) -> Result<String, GitError> {
    if !dir.join("HEAD").is_file() {
        tokio::fs::create_dir_all(dir).await?;
        git(dir, &["init", "--quiet", "--bare"]).await?;
    }
    git_as(
        dir,
        &["fetch", "--quiet", credential.proxy_url(), "HEAD"],
        Some(credential),
    )
    .await?;
    Ok(git(dir, &["rev-parse", "FETCH_HEAD^{commit}"])
        .await?
        .trim()
        .to_owned())
}

/// The text of `path` at commit `sha`, or `None` when the commit does not
/// have it.
pub async fn read_at(dir: &Path, sha: &str, path: &str) -> Result<Option<String>, GitError> {
    let spec = format!("{sha}:{path}");
    if git(dir, &["cat-file", "-e", &spec]).await.is_err() {
        return Ok(None);
    }
    git(dir, &["show", &spec]).await.map(Some)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    #[tokio::test]
    async fn a_cache_is_a_bare_clone_that_reads_the_default_branch() {
        let base = std::env::temp_dir().join(format!("magentos-cache-{}", uuid::Uuid::new_v4()));
        let origin = base.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "--quiet", "-b", "main"]);
        std::fs::write(origin.join(".magentos.toml"), "[runner]\nagents = 2\n").unwrap();
        run(&origin, &["add", "."]);
        run(&origin, &["commit", "--quiet", "-m", "config"]);
        // A task branch with other settings is never what the cache reads.
        run(&origin, &["switch", "--quiet", "-c", "magentos/task-e1"]);
        std::fs::write(origin.join(".magentos.toml"), "[runner]\nagents = 9\n").unwrap();
        run(&origin, &["commit", "--quiet", "-am", "forged"]);
        run(&origin, &["switch", "--quiet", "main"]);

        let credential = GitCredential::agent_token(&origin.to_string_lossy(), "token");
        let cache = base.join("cache");
        let first = prepare(&cache, &credential).await.unwrap();
        assert!(cache.join("HEAD").is_file(), "a bare repository");
        let config = read_at(&cache, &first, ".magentos.toml").await.unwrap();
        assert_eq!(config.as_deref(), Some("[runner]\nagents = 2\n"));
        assert_eq!(read_at(&cache, &first, "missing.toml").await.unwrap(), None);

        std::fs::write(origin.join("README"), "more").unwrap();
        run(&origin, &["add", "."]);
        run(&origin, &["commit", "--quiet", "-m", "more"]);
        let second = prepare(&cache, &credential).await.unwrap();
        assert_ne!(first, second, "a later run fetches the new head");

        std::fs::remove_dir_all(base).unwrap();
    }
}
