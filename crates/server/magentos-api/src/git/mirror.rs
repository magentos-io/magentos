//! The mirrors: one bare repository per repository, fetched from the Git host
//! with the repository's connection. A mirror is a cache: deleting it loses
//! nothing, the next request fetches it again.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use magentos_contracts::{RepositoryId, RepositoryResponse};
use magentos_providers::GitHttpAuthorization;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use url::Url;

use super::{
    GitProxySettings,
    command::{authorize, git, run},
    error::GitError,
};

/// When each mirror was last fetched, `None` before the first fetch.
type FetchState = Option<Instant>;

/// The mirrors of every repository, and the lock that keeps one fetch or push
/// at a time on each.
pub(crate) struct Mirrors {
    settings: GitProxySettings,
    states: Mutex<HashMap<RepositoryId, Arc<AsyncMutex<FetchState>>>>,
}

/// A mirror ready to serve, locked while the guard lives.
pub(crate) struct Mirror {
    pub(crate) path: PathBuf,
    pub(crate) _guard: OwnedMutexGuard<FetchState>,
}

impl Mirrors {
    /// Prepares `settings.mirror_dir` and the hook every mirror runs.
    pub(crate) fn new(settings: GitProxySettings) -> io::Result<Self> {
        std::fs::create_dir_all(&settings.mirror_dir)?;
        let hooks = hooks_dir(&settings.mirror_dir);
        std::fs::create_dir_all(&hooks)?;
        write_hook(&hooks.join("pre-receive"), &settings.hook_program)?;
        Ok(Self {
            settings,
            states: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn settings(&self) -> &GitProxySettings {
        &self.settings
    }

    /// The directory of the hooks every mirror runs on a push.
    pub(crate) fn hooks_dir(&self) -> PathBuf {
        hooks_dir(&self.settings.mirror_dir)
    }

    /// Checks that the proxy may reach `remote` at all.
    pub(crate) fn check_remote(&self, remote: &Url) -> Result<(), GitError> {
        match remote.scheme() {
            "https" | "http" => Ok(()),
            "file" if self.settings.allow_local_remotes => Ok(()),
            _ => Err(GitError::BadRequest(
                "the repository's remote must be an http or https URL to be served by the Git proxy"
                    .to_owned(),
            )),
        }
    }

    /// Returns the mirror of `repository`, created and fetched from its remote
    /// when missing or older than the fetch interval, and locked until the
    /// returned guard is dropped. Its `HEAD` is the repository's default ref,
    /// so a clone checks that branch out.
    pub(crate) async fn open(
        &self,
        repository: &RepositoryResponse,
        authorization: &GitHttpAuthorization,
    ) -> Result<Mirror, GitError> {
        let repository_id = repository.id;
        let remote = &repository.git_remote_url;
        self.check_remote(remote)?;
        let state = {
            let mut states = self
                .states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Arc::clone(states.entry(repository_id).or_default())
        };
        let mut last_fetch = state.lock_owned().await;
        let path = self
            .settings
            .mirror_dir
            .join(format!("{}.git", repository_id.0));
        if !path.join("HEAD").is_file() {
            self.create(&path).await?;
            *last_fetch = None;
        }
        let stale =
            last_fetch.is_none_or(|fetched| fetched.elapsed() >= self.settings.fetch_interval);
        if stale {
            self.fetch(&path, remote, authorization).await?;
            self.point_head(&path, &repository.default_ref).await?;
            *last_fetch = Some(Instant::now());
        }
        Ok(Mirror {
            path,
            _guard: last_fetch,
        })
    }

    async fn create(&self, path: &Path) -> Result<(), GitError> {
        let dir = &self.settings.mirror_dir;
        let failed = |message: String| {
            GitError::Unavailable(format!("cannot create the repository mirror: {message}"))
        };
        let _ = tokio::fs::remove_dir_all(path).await;
        run(
            git(dir),
            [
                "init".as_ref(),
                "--bare".as_ref(),
                "--quiet".as_ref(),
                path.as_os_str(),
            ],
        )
        .await
        .map_err(failed)?;
        let max_input = self.settings.max_request_bytes.to_string();
        for (key, value) in [
            // A task branch is replaced by a later run of the same lease, so
            // forced updates are allowed; the hook decides which ref moves.
            ("receive.denyNonFastForwards", "false"),
            ("receive.denyDeletes", "true"),
            ("receive.fsckObjects", "true"),
            ("receive.maxInputSize", max_input.as_str()),
            ("uploadpack.allowFilter", "false"),
            ("gc.autoDetach", "false"),
        ] {
            let mut command = git(dir);
            command.arg("-C").arg(path);
            run(command, ["config", key, value]).await.map_err(failed)?;
        }
        Ok(())
    }

    async fn point_head(&self, path: &Path, default_ref: &str) -> Result<(), GitError> {
        let mut command = git(&self.settings.mirror_dir);
        command.arg("-C").arg(path);
        // A repository records its default ref as GitHub names it (`main`), but
        // `symbolic-ref` only takes a full ref.
        let full_ref = if default_ref.starts_with("refs/") {
            default_ref.to_owned()
        } else {
            format!("refs/heads/{default_ref}")
        };
        run(command, ["symbolic-ref", "HEAD", full_ref.as_str()])
            .await
            .map(drop)
            .map_err(|message| {
                GitError::Unavailable(format!(
                    "cannot point the mirror at {default_ref}: {message}"
                ))
            })
    }

    async fn fetch(
        &self,
        path: &Path,
        remote: &Url,
        authorization: &GitHttpAuthorization,
    ) -> Result<(), GitError> {
        let mut command = git(&self.settings.mirror_dir);
        authorize(&mut command, authorization);
        command.arg("-C").arg(path);
        run(
            command,
            [
                "fetch",
                "--quiet",
                "--prune",
                "--no-tags",
                remote.as_str(),
                "+refs/heads/*:refs/heads/*",
            ],
        )
        .await
        .map(drop)
        .map_err(|message| {
            GitError::Unavailable(format!(
                "cannot fetch the repository from its host: {message}"
            ))
        })
    }
}

fn hooks_dir(mirror_dir: &Path) -> PathBuf {
    mirror_dir.join(".hooks")
}

/// Writes the `pre-receive` hook, which runs `program git-hook pre-receive`.
fn write_hook(path: &Path, program: &Path) -> io::Result<()> {
    // Git runs hooks with `sh`, also on Windows, where it reads `/` better.
    let program = program.to_string_lossy().replace('\\', "/");
    let quoted = format!("'{}'", program.replace('\'', r"'\''"));
    std::fs::write(
        path,
        format!(
            "#!/bin/sh\n# Written by magentos-api: the Git proxy's push checks.\nexec {quoted} git-hook pre-receive\n"
        ),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
