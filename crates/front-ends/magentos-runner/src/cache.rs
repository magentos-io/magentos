//! The runner's cache: a bare clone of each repository it has worked on,
//! fetched only through the Magentos Git proxy with an agent's token.
//!
//! A cache directory is the bare repository itself: the worktrees go under its
//! `.magentos/`, and Git ignores them. No Git host credential is needed. Each
//! task reads `.magentos.toml` from the repository's default branch, never
//! from a task branch: a harness could write that branch, the default branch
//! it cannot.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use magentos_contracts::RepositoryId;

use crate::{
    config::{CONFIG_FILE, Config, ConfigError, RepositoryConfig},
    git::{GitError, GitRepo, git},
    prompt,
};

/// The directory of the caches: `$XDG_CACHE_HOME/magentos/runner`, or
/// `~/.cache/magentos/runner`.
pub fn default_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))?;
    Some(base.join("magentos").join("runner"))
}

/// The cached repositories, each at `<dir>/<id>.git`. Sessions share one
/// [`GitRepo`] per repository, so their Git commands take turns on it, and a
/// long first clone does not hold the other repositories up.
pub struct Repositories {
    dir: PathBuf,
    open: Mutex<HashMap<RepositoryId, Arc<GitRepo>>>,
}

impl Repositories {
    /// The caches under `dir`, an absolute path.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            open: Mutex::default(),
        }
    }

    /// The cache of `repository`, which may not have been cloned yet.
    pub fn get(&self, repository: RepositoryId) -> Arc<GitRepo> {
        self.open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(repository)
            .or_insert_with(|| {
                Arc::new(GitRepo::new(self.dir.join(format!("{}.git", repository.0))))
            })
            .clone()
    }

    /// The repositories cloned here, in ID order.
    pub fn cached(&self) -> Vec<RepositoryId> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut cached: Vec<RepositoryId> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().join("HEAD").is_file())
            .filter_map(|entry| {
                let name = entry.file_name();
                let id = name.to_str()?.strip_suffix(".git")?;
                uuid::Uuid::parse_str(id).ok().map(RepositoryId)
            })
            .collect();
        cached.sort_by_key(|id| id.0);
        cached
    }
}

/// How a task of one repository is worked on.
pub struct Project {
    /// The host's configuration with the repository's part.
    pub config: Config,
    /// The prompt template.
    pub template: String,
    /// What the repository's file says that the runner does not take from it.
    pub ignored: Vec<&'static str>,
}

/// Reads `.magentos.toml` and its prompt template at commit `head` of the
/// repository at `dir`, on top of the `host`'s configuration.
pub async fn project(host: &Config, dir: &Path, head: &str) -> Result<Project, ConfigError> {
    let unreadable = |error: GitError| ConfigError::Invalid(error.to_string());
    let repository = match read_at(dir, head, CONFIG_FILE).await.map_err(unreadable)? {
        Some(text) => RepositoryConfig::parse(&text)?,
        None => RepositoryConfig::default(),
    };
    let ignored = repository.ignored();
    let config = host.with_repository(repository)?;
    let template = match (&config.prompt.template, &config.prompt.template_file) {
        (Some(template), _) => template.clone(),
        (None, None) => prompt::DEFAULT_TEMPLATE.to_owned(),
        (None, Some(file)) => {
            let path = file.to_string_lossy().replace('\\', "/");
            let text = read_at(dir, head, &path)
                .await
                .map_err(unreadable)?
                .ok_or_else(|| {
                    ConfigError::Invalid(format!(
                        "the default branch has no prompt template {path}"
                    ))
                })?;
            prompt::validate(&text)
                .map_err(|error| ConfigError::Invalid(format!("{path}: {error}")))?;
            text
        }
    };
    Ok(Project {
        config,
        template,
        ignored,
    })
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
    use crate::git::GitCredential;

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
    async fn a_repository_is_cached_bare_and_reads_the_default_branch() {
        let base = std::env::temp_dir().join(format!("magentos-cache-{}", uuid::Uuid::new_v4()));
        let origin = base.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "--quiet", "-b", "main"]);
        std::fs::write(
            origin.join(".magentos.toml"),
            "[[checks]]\nname = \"a\"\nrun = \"true\"\n",
        )
        .unwrap();
        run(&origin, &["add", "."]);
        run(&origin, &["commit", "--quiet", "-m", "config"]);
        // A task branch with other settings is never what the cache reads.
        run(&origin, &["switch", "--quiet", "-c", "magentos/task-e1"]);
        std::fs::write(
            origin.join(".magentos.toml"),
            "[[checks]]\nname = \"b\"\nrun = \"false\"\n",
        )
        .unwrap();
        run(&origin, &["commit", "--quiet", "-am", "forged"]);
        run(&origin, &["switch", "--quiet", "main"]);

        let credential = GitCredential::agent_token(&origin.to_string_lossy(), "token");
        let id = RepositoryId(uuid::Uuid::new_v4());
        let repositories = Repositories::new(base.join("cache"));
        assert!(repositories.cached().is_empty());
        let repo = repositories.get(id);
        let cache = repo.root().to_owned();
        let first = repo.sync(&credential).await.unwrap();
        assert_eq!(repositories.cached(), [id]);
        assert!(cache.join("HEAD").is_file(), "a bare repository");
        let config = read_at(&cache, &first, ".magentos.toml").await.unwrap();
        assert_eq!(
            config.as_deref(),
            Some("[[checks]]\nname = \"a\"\nrun = \"true\"\n")
        );
        assert_eq!(read_at(&cache, &first, "missing.toml").await.unwrap(), None);

        std::fs::write(origin.join("README"), "more").unwrap();
        run(&origin, &["add", "."]);
        run(&origin, &["commit", "--quiet", "-m", "more"]);
        let second = repo.sync(&credential).await.unwrap();
        assert_ne!(first, second, "a later run fetches the new head");

        std::fs::remove_dir_all(base).unwrap();
    }
}
