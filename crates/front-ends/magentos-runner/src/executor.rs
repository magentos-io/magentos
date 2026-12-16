//! Where the harness and the checks run: on the host, or in one Docker
//! container per task.
//!
//! A task container mounts the task's worktree, the repository's Git
//! directory (the worktree's commits go there), and the task's run directory
//! (its prompt), each at its own path, so Git finds them as it does on the
//! host. A Windows host has no such path in a Linux container: `C:\Users\me\x`
//! is mounted at `/c/Users/me/x`, the paths in the commands and variables are
//! translated, and Git is told where the worktree is by its environment. It
//! runs as the runner's user and is limited to the capacity the task
//! reserves (`io.magentos.task.requires.capacity.{memory,cpu,gpu}`): the
//! reservation the server counted becomes what the kernel enforces.
//!
//! The harness and the checks run in it through `docker exec`. Their
//! variables, the task's secrets among them, go to the `docker` command's own
//! environment and are passed by name (`--env NAME`): no value reaches a
//! command line or a file. Git and the agent's token stay on the host: the
//! runner fetches, pushes, and proposes outside the container.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
};

use magentos_contracts::Quantity;
use tokio::process::Command;

use crate::{config::ExecutorConfig, process::Spec};

/// Where a kit's tool cache is mounted in a container.
pub const TOOLS_MOUNT: &str = "/opt/magentos/tools";

/// What a kit adds to a task container: the closed sandbox its profile
/// describes. Without it the container is as before.
#[derive(Clone, Debug, Default)]
pub struct Hardening {
    /// Memory limit in mebibytes, when the task reserves none.
    pub memory_mib: Option<u64>,
    /// CPU limit in thousandths of a core, when the task reserves none.
    pub cpu_millis: Option<u64>,
    /// The most processes the container may have.
    pub processes: Option<u64>,
    /// Whether the container may reach the egress proxy. Without, it has no
    /// network at all.
    pub network: bool,
    /// The tool cache, mounted read-only at [`TOOLS_MOUNT`].
    pub tools_root: Option<PathBuf>,
    /// The kit's verified image, used instead of the configured one.
    pub image: Option<String>,
}

/// Where a workspace volume is mounted in the container.
pub const WORKSPACE: &str = "/magentos/work";

/// A running task container.
#[derive(Clone, Debug)]
pub struct Container {
    name: String,
    /// The Docker volume that holds the task's clone, when it is cloned in
    /// the container rather than mounted from the host.
    volume: Option<String>,
    keep_volume: std::sync::Arc<std::sync::atomic::AtomicBool>,
    paths: PathMap,
    git_env: Vec<(String, String)>,
    /// Variables of every command: where a read-only container may write,
    /// and the tools' directories on its `PATH`.
    extra_env: Vec<(String, String)>,
    /// The containers of the other packs of a repository in several
    /// languages, each of its own image over the same worktree.
    sidecars: Vec<Container>,
}

/// A task's clone made in its container, in a Docker volume the host never
/// sees: the container clones from the runner's read-only cache.
#[derive(Clone, Debug)]
pub struct Volume {
    /// The volume's name.
    pub name: String,
    /// The runner's bare clone, mounted read-only to clone from.
    pub cache: PathBuf,
}

/// What a task container mounts.
#[derive(Clone, Debug)]
pub struct Mounts {
    /// The task's clone in a volume; the worktree and Git directory below are
    /// then not mounted.
    pub volume: Option<Volume>,
    /// The task's worktree, where the harness and the checks run.
    pub worktree: PathBuf,
    /// The repository's Git directory, which the worktree's commits write.
    pub git_dir: PathBuf,
    /// The task's run directory, which holds its prompt; read-only.
    pub run_dir: PathBuf,
}

impl Container {
    /// Starts the container of task `slug`, limited to `reserved`.
    pub async fn start(
        config: &ExecutorConfig,
        slug: &str,
        mounts: &Mounts,
        reserved: &BTreeMap<String, Quantity>,
        hardening: Option<&Hardening>,
    ) -> Result<Self, String> {
        let name = format!("magentos-{slug}");
        // A container left by a crashed run of the same lease.
        let _ = docker(&["rm", "--force", &name]).await;

        let image = hardening
            .and_then(|hardening| hardening.image.as_deref())
            .or(config.image.as_deref())
            .ok_or("no image: the kit gave none and runner.executor.image is not set")?;
        let user = user().await;
        if let Some(volume) = &mounts.volume {
            // A new volume belongs to root; the task's user must write it.
            let owner = user.clone().unwrap_or_else(|| "0:0".to_owned());
            docker(&[
                "run",
                "--rm",
                "--user",
                "0",
                "--entrypoint",
                "sh",
                "--volume",
                &format!("{}:{WORKSPACE}", volume.name),
                image,
                "-c",
                &format!("chown {owner} {WORKSPACE}"),
            ])
            .await
            .map_err(|error| format!("cannot prepare the workspace volume: {error}"))?;
        }
        let args = run_args(config, &name, mounts, reserved, &user, image, hardening);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        docker(&args)
            .await
            .map_err(|error| format!("cannot start the task container: {error}"))?;
        let (paths, git_env) = match &mounts.volume {
            Some(volume) => (
                PathMap::new(&[&volume.cache, &mounts.run_dir]),
                vec![
                    // The container's user does not own the cache.
                    ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
                    ("GIT_CONFIG_KEY_0".to_owned(), "safe.directory".to_owned()),
                    ("GIT_CONFIG_VALUE_0".to_owned(), "*".to_owned()),
                ],
            ),
            None => {
                let paths = PathMap::new(&[&mounts.worktree, &mounts.git_dir, &mounts.run_dir]);
                let git_env = git_env(mounts, &paths);
                (paths, git_env)
            }
        };
        let mut extra_env = Vec::new();
        if hardening.is_some() || mounts.volume.is_some() {
            // The root is read-only, so programs keep their state in /tmp.
            extra_env.push(("HOME".to_owned(), "/tmp/home".to_owned()));
        }
        for name in &config.pass_env {
            if let Ok(value) = std::env::var(name) {
                extra_env.push((name.clone(), value));
            }
        }
        Ok(Self {
            name,
            volume: mounts.volume.as_ref().map(|volume| volume.name.clone()),
            keep_volume: Default::default(),
            paths,
            git_env,
            extra_env,
            sidecars: Vec::new(),
        })
    }

    /// Adds the container of another pack, which runs the checks marked for
    /// it.
    pub fn add_sidecar(&mut self, sidecar: Container) {
        self.sidecars.push(sidecar);
    }

    /// The container that runs `check`: its pack's sidecar, else this one.
    pub fn for_check(&self, check: &crate::config::Check) -> &Container {
        check
            .sidecar
            .and_then(|index| self.sidecars.get(index))
            .unwrap_or(self)
    }

    /// The names of the sidecars.
    pub fn sidecar_names(&self) -> Vec<&str> {
        self.sidecars.iter().map(Container::name).collect()
    }

    /// Puts `directories`, given relative to the tool cache, in front of the
    /// container's `PATH` for every command.
    pub async fn add_tools(&mut self, directories: &[PathBuf]) {
        if directories.is_empty() {
            return;
        }
        let base = docker(&["exec", &self.name, "printenv", "PATH"])
            .await
            .map(|path| path.trim().to_owned())
            .unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_owned());
        let tools: Vec<String> = directories
            .iter()
            .map(|directory| {
                let relative = directory
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                format!("{TOOLS_MOUNT}/{relative}")
            })
            .collect();
        self.extra_env
            .push(("PATH".to_owned(), format!("{}:{base}", tools.join(":"))));
    }

    /// Removes the volume a crashed run of the same lease left, so that the
    /// lease starts again from the commit.
    pub async fn reset_volume(name: &str) {
        let _ = docker(&["volume", "rm", "--force", name]).await;
    }

    /// Whether the clone lives in the container's volume.
    pub fn has_volume(&self) -> bool {
        self.volume.is_some()
    }

    /// Keeps the volume of the clone when the container is removed, for
    /// inspection.
    pub fn keep_workspace(&self) {
        self.keep_volume
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// The volume's name, when it is kept.
    pub fn kept_volume(&self) -> Option<&str> {
        self.volume
            .as_deref()
            .filter(|_| self.keep_volume.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Runs `program args` in the container at `cwd`, with `env`, and returns
    /// its standard output.
    pub async fn run(
        &self,
        cwd: &str,
        env: &[(String, String)],
        program: &str,
        args: &[&str],
    ) -> Result<String, String> {
        let mut command: Vec<String> = vec!["exec".into(), "--workdir".into(), cwd.to_owned()];
        for (name, value) in self.git_env.iter().chain(&self.extra_env).chain(env) {
            command.extend(["--env".to_owned(), format!("{name}={value}")]);
        }
        command.push(self.name.clone());
        command.push(program.to_owned());
        command.extend(args.iter().map(|arg| (*arg).to_owned()));
        let refs: Vec<&str> = command.iter().map(String::as_str).collect();
        docker(&refs).await
    }

    /// Clones the runner's cache `cache` into the workspace, with its objects
    /// shared, and checks `sha` out on the new branch `branch`.
    pub async fn clone_workspace(
        &self,
        cache: &Path,
        branch: &str,
        sha: &str,
    ) -> Result<(), String> {
        let source = container_path(&cache.to_string_lossy());
        self.run(
            "/",
            &[],
            "git",
            &[
                "clone",
                "--quiet",
                "--no-checkout",
                "--shared",
                &source,
                WORKSPACE,
            ],
        )
        .await
        .map_err(|error| format!("cannot clone the repository in the container: {error}"))?;
        self.run(
            WORKSPACE,
            &[],
            "git",
            &["checkout", "--quiet", "-B", branch, sha],
        )
        .await
        .map_err(|error| format!("cannot check out {sha} in the container: {error}"))?;
        Ok(())
    }

    /// Copies the commits since `base` out of the workspace, as a bundle at
    /// `destination` on the host.
    pub async fn bundle(&self, base: &str, destination: &Path) -> Result<(), String> {
        let inside = "/tmp/magentos.bundle";
        self.run(
            WORKSPACE,
            &[],
            "git",
            &[
                "bundle",
                "create",
                "--quiet",
                inside,
                &format!("{base}..HEAD"),
            ],
        )
        .await?;
        let from = format!("{}:{inside}", self.name);
        docker(&["cp", &from, &destination.to_string_lossy()])
            .await
            .map(|_| ())
    }

    /// Copies `source` on the host into the workspace at `target`.
    pub async fn copy_in(&self, source: &Path, target: &str) -> Result<(), String> {
        let to = format!("{}:{target}", self.name);
        docker(&["cp", &source.to_string_lossy(), &to])
            .await
            .map(|_| ())
    }

    /// The container's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `spec`, run in the container through `docker exec`.
    pub fn wrap(&self, mut spec: Spec) -> Spec {
        for (name, value) in &self.extra_env {
            if !spec.env.iter().any(|(set, _)| set == name) {
                spec.env.push((name.clone(), value.clone()));
            }
        }
        exec_spec(&self.name, &self.paths, &self.git_env, spec)
    }

    /// Stops the container, giving its processes `timeout` seconds, and
    /// removes it.
    pub async fn stop(&self, timeout: u64) {
        for sidecar in &self.sidecars {
            let _ = docker(&["stop", "--time", &timeout.to_string(), &sidecar.name]).await;
            let _ = docker(&["rm", "--force", &sidecar.name]).await;
        }
        let _ = docker(&["stop", "--time", &timeout.to_string(), &self.name]).await;
        let _ = docker(&["rm", "--force", &self.name]).await;
        if let Some(volume) = &self.volume
            && self.kept_volume().is_none()
        {
            let _ = docker(&["volume", "rm", "--force", volume]).await;
        }
    }
}

/// The `docker run` arguments of a task container.
fn run_args(
    config: &ExecutorConfig,
    name: &str,
    mounts: &Mounts,
    reserved: &BTreeMap<String, Quantity>,
    user: &Option<String>,
    image: &str,
    hardening: Option<&Hardening>,
) -> Vec<String> {
    let mut args: Vec<String> = ["run", "--detach", "--init", "--name", name]
        .map(str::to_owned)
        .to_vec();
    args.extend(["--label".to_owned(), "io.magentos.runner=task".to_owned()]);
    if let Some(user) = user {
        args.extend(["--user".to_owned(), user.clone()]);
    }
    let mut sources: Vec<(&PathBuf, &str)> = Vec::new();
    match &mounts.volume {
        Some(volume) => {
            args.extend([
                "--volume".to_owned(),
                format!("{}:{WORKSPACE}", volume.name),
            ]);
            sources.push((&volume.cache, ":ro"));
        }
        None => {
            sources.push((&mounts.worktree, ""));
            sources.push((&mounts.git_dir, ""));
        }
    }
    sources.push((&mounts.run_dir, ":ro"));
    for (source, mode) in sources {
        let source = source.to_string_lossy();
        let target = container_path(&source);
        if target == source {
            args.extend(["--volume".to_owned(), format!("{source}:{source}{mode}")]);
        } else {
            // `--volume` would split at the drive letter's colon.
            let readonly = if mode.is_empty() { "" } else { ",readonly" };
            args.extend([
                "--mount".to_owned(),
                format!("type=bind,source={source},target={target}{readonly}"),
            ]);
        }
    }
    for mount in &config.mounts {
        args.extend(["--volume".to_owned(), mount.clone()]);
    }
    match hardening {
        Some(hardening) if !hardening.network => {
            args.extend(["--network".to_owned(), "none".to_owned()]);
        }
        _ => {
            if let Some(network) = &config.network {
                args.extend(["--network".to_owned(), network.clone()]);
            }
            if hardening.is_some() {
                // How the container names the proxy on the host.
                args.extend([
                    "--add-host".to_owned(),
                    "host.docker.internal:host-gateway".to_owned(),
                ]);
            }
        }
    }
    args.extend(limits(reserved));
    if let Some(hardening) = hardening {
        args.extend(hardening_args(hardening, reserved));
    }
    args.extend([
        "--workdir".to_owned(),
        match &mounts.volume {
            // Docker creates a workdir as root over the volume: every exec
            // names its own directory instead.
            Some(_) => "/".to_owned(),
            None => container_path(&mounts.worktree.to_string_lossy()),
        },
    ]);
    // Whatever the image's entrypoint, the container only waits for `exec`.
    args.extend(["--entrypoint".to_owned(), "sleep".to_owned()]);
    args.extend([image.to_owned(), "infinity".to_owned()]);
    args
}

/// The arguments that close a container for a kit: no capabilities, no new
/// privileges, a read-only root with a scratch directory, and the profile's
/// limits where the task reserved none.
fn hardening_args(hardening: &Hardening, reserved: &BTreeMap<String, Quantity>) -> Vec<String> {
    let mut args: Vec<String> = [
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--read-only",
        "--tmpfs=/tmp:rw,exec,mode=1777,size=2g",
    ]
    .map(str::to_owned)
    .to_vec();
    if let Some(processes) = hardening.processes {
        args.push(format!("--pids-limit={processes}"));
    }
    if !reserved.contains_key("memory")
        && let Some(memory) = hardening.memory_mib
    {
        args.push(format!("--memory={memory}m"));
    }
    if !reserved.contains_key("cpu")
        && let Some(cpu) = hardening.cpu_millis.filter(|cpu| *cpu > 0)
    {
        args.push(format!("--cpus={}.{:03}", cpu / 1000, cpu % 1000));
    }
    if let Some(root) = &hardening.tools_root {
        args.extend([
            "--volume".to_owned(),
            format!("{}:{TOOLS_MOUNT}:ro", root.to_string_lossy()),
        ]);
    }
    args
}

/// The limits that enforce a reservation: `--memory` in bytes, `--cpus` in
/// cores, and `--gpus` as a count rounded up. Other capacities are counted
/// by the server only.
pub fn limits(reserved: &BTreeMap<String, Quantity>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(memory) = reserved.get("memory") {
        args.push(format!("--memory={}b", memory.0 / 1000));
    }
    if let Some(cpu) = reserved.get("cpu").filter(|cpu| cpu.0 > 0) {
        args.push(format!("--cpus={}.{:03}", cpu.0 / 1000, cpu.0 % 1000));
    }
    if let Some(gpu) = reserved.get("gpu").filter(|gpu| gpu.0 > 0) {
        args.push(format!("--gpus={}", gpu.0.div_ceil(1000)));
    }
    args
}

fn exec_spec(
    container: &str,
    paths: &PathMap,
    git_env: &[(String, String)],
    mut spec: Spec,
) -> Spec {
    let mut args = vec!["exec".to_owned()];
    if spec.stdin.is_some() || spec.keep_stdin {
        args.push("--interactive".to_owned());
    }
    args.extend([
        "--workdir".to_owned(),
        paths.apply(&spec.cwd.to_string_lossy()),
    ]);
    for (_, value) in &mut spec.env {
        *value = paths.apply(value);
    }
    spec.env.extend(git_env.iter().cloned());
    for (name, _) in &spec.env {
        args.extend(["--env".to_owned(), name.clone()]);
    }
    args.push(container.to_owned());
    args.push(spec.program.clone());
    args.extend(spec.args.iter().map(|arg| paths.apply(arg)));
    Spec {
        program: "docker".to_owned(),
        args,
        // The `docker` command runs on the host, in the worktree when it is
        // there; a clone made in the container has no host directory.
        cwd: if spec.cwd.is_dir() {
            spec.cwd
        } else {
            std::env::temp_dir()
        },
        ..spec
    }
}

/// How a host path is named in the container: itself, except on Windows, where
/// `C:\Users\me` is `/c/Users/me`.
pub fn container_path(host: &str) -> String {
    let text = host.strip_prefix(r"\\?\").unwrap_or(host);
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let rest = text[2..].replace('\\', "/");
        format!(
            "/{}/{}",
            bytes[0].to_ascii_lowercase() as char,
            rest.trim_start_matches('/')
        )
    } else {
        host.to_owned()
    }
}

/// The mounted host paths that the container names differently, to translate
/// the paths in a command and its variables.
#[derive(Clone, Debug, Default)]
pub struct PathMap(Vec<(String, String)>);

impl PathMap {
    fn new(paths: &[&Path]) -> Self {
        let mut entries: Vec<(String, String)> = paths
            .iter()
            .filter_map(|path| {
                let host = path.to_string_lossy();
                let target = container_path(&host);
                (target != host).then(|| {
                    let host = host.strip_prefix(r"\\?\").unwrap_or(&host);
                    (host.replace('\\', "/"), target)
                })
            })
            .collect();
        // The longest first: a worktree can lie inside the Git directory.
        entries.sort_by_key(|(host, _)| std::cmp::Reverse(host.len()));
        entries.dedup();
        Self(entries)
    }

    /// Whether every path is the same in the container.
    fn is_identity(&self) -> bool {
        self.0.is_empty()
    }

    /// `text` with the mounted host paths it holds translated; unchanged when
    /// it holds none.
    pub fn apply(&self, text: &str) -> String {
        let mut out = text.replace('\\', "/");
        let mut changed = false;
        for (host, target) in &self.0 {
            if out.contains(host.as_str()) {
                out = out.replace(host.as_str(), target);
                changed = true;
            }
        }
        if changed { out } else { text.to_owned() }
    }
}

/// What tells Git, in a container whose paths differ from the host's, where
/// the worktree is: its `.git` file names a host path the container lacks.
/// Nothing when the paths are the same.
fn git_env(mounts: &Mounts, paths: &PathMap) -> Vec<(String, String)> {
    if paths.is_identity() {
        return Vec::new();
    }
    let mut env = vec![
        (
            "GIT_WORK_TREE".to_owned(),
            paths.apply(&mounts.worktree.to_string_lossy()),
        ),
        (
            "GIT_COMMON_DIR".to_owned(),
            paths.apply(&mounts.git_dir.to_string_lossy()),
        ),
        // The container's user does not own the mounted files.
        ("GIT_CONFIG_COUNT".to_owned(), "1".to_owned()),
        ("GIT_CONFIG_KEY_0".to_owned(), "safe.directory".to_owned()),
        ("GIT_CONFIG_VALUE_0".to_owned(), "*".to_owned()),
    ];
    if let Some(dir) = std::fs::read_to_string(mounts.worktree.join(".git"))
        .ok()
        .and_then(|text| {
            text.trim()
                .strip_prefix("gitdir:")
                .map(|dir| dir.trim().to_owned())
        })
    {
        env.push(("GIT_DIR".to_owned(), paths.apply(&dir)));
    }
    env
}

/// `uid:gid` of the runner, so what the container writes stays the runner's.
async fn user() -> Option<String> {
    let id = |flag: &'static str| async move {
        let output = Command::new("id").arg(flag).output().await.ok()?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (output.status.success() && !text.is_empty()).then_some(text)
    };
    Some(format!("{}:{}", id("-u").await?, id("-g").await?))
}

/// Runs `docker args` and returns its standard output.
async fn docker(args: &[&str]) -> Result<String, String> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|error| format!("cannot run docker: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// What keeps the Docker executor from running: Docker missing or its daemon
/// unreachable, or the image absent.
pub async fn preflight(config: &ExecutorConfig) -> Vec<String> {
    if let Err(error) = docker(&["version", "--format", "{{.Server.Version}}"]).await {
        return vec![format!(
            "the docker executor needs a running Docker: {error}"
        )];
    }
    let mut problems = Vec::new();
    let images: std::collections::BTreeSet<&str> = config
        .image
        .iter()
        .map(String::as_str)
        .chain(config.images.values().map(String::as_str))
        .collect();
    for image in images {
        if docker(&["image", "inspect", "--format", "{{.Id}}", image])
            .await
            .is_err()
        {
            problems.push(format!(
                "the image {image} is not on this host: run `docker pull {image}`"
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quantity(text: &str) -> Quantity {
        Quantity::parse(text).unwrap()
    }

    #[test]
    fn a_verified_kit_image_replaces_the_hosts_image() {
        let config = ExecutorConfig {
            image: Some("host:1".to_owned()),
            ..ExecutorConfig::default()
        };
        let mounts = Mounts {
            volume: None,
            worktree: PathBuf::from("/repo/w"),
            git_dir: PathBuf::from("/repo/.git"),
            run_dir: PathBuf::from("/repo/r"),
        };
        let hardening = Hardening {
            image: Some("registry.example/kit:1".to_owned()),
            network: true,
            ..Hardening::default()
        };

        let args = run_args(
            &config,
            "magentos-t",
            &mounts,
            &BTreeMap::new(),
            &None,
            "registry.example/kit:1",
            Some(&hardening),
        );

        assert!(args.contains(&"--cap-drop=ALL".to_owned()));
        assert!(
            !args.contains(&"--network".to_owned()),
            "reaching the proxy needs a network"
        );
        assert!(args.contains(&"--add-host".to_owned()));
        assert_eq!(args[args.len() - 2], "registry.example/kit:1");
        let closed = run_args(
            &config,
            "magentos-t",
            &mounts,
            &BTreeMap::new(),
            &None,
            "host:1",
            Some(&Hardening::default()),
        );
        let at = closed.iter().position(|arg| arg == "--network").unwrap();
        assert_eq!(closed[at + 1], "none", "no proxy, no network");
    }

    #[test]
    fn a_reservation_becomes_container_limits() {
        let reserved = BTreeMap::from([
            ("memory".to_owned(), quantity("2gib")),
            ("cpu".to_owned(), quantity("1500m")),
            ("gpu".to_owned(), quantity("0.5")),
            ("disk".to_owned(), quantity("10gb")),
        ]);
        assert_eq!(
            limits(&reserved),
            ["--memory=2147483648b", "--cpus=1.500", "--gpus=1"]
        );
        assert!(limits(&BTreeMap::new()).is_empty());
    }

    #[test]
    fn a_container_mounts_its_task_at_the_same_paths() {
        let config = ExecutorConfig {
            network: Some("none".to_owned()),
            mounts: vec!["/cache:/cache:ro".to_owned()],
            ..ExecutorConfig::default()
        };
        let mounts = Mounts {
            volume: None,
            worktree: PathBuf::from("/repo/.magentos/worktrees/t-e1"),
            git_dir: PathBuf::from("/repo/.git"),
            run_dir: PathBuf::from("/repo/.magentos/runs/a/t-e1"),
        };
        let reserved = BTreeMap::from([("memory".to_owned(), quantity("1gib"))]);
        let args = run_args(
            &config,
            "magentos-t-e1",
            &mounts,
            &reserved,
            &Some("501:20".to_owned()),
            "ghcr.io/acme/dev:1",
            None,
        )
        .join(" ");
        for expected in [
            "--name magentos-t-e1",
            "--user 501:20",
            "--volume /repo/.magentos/worktrees/t-e1:/repo/.magentos/worktrees/t-e1 ",
            "--volume /repo/.git:/repo/.git ",
            "--volume /repo/.magentos/runs/a/t-e1:/repo/.magentos/runs/a/t-e1:ro",
            "--volume /cache:/cache:ro",
            "--network none",
            "--memory=1073741824b",
            "--workdir /repo/.magentos/worktrees/t-e1 --entrypoint sleep ghcr.io/acme/dev:1 infinity",
        ] {
            assert!(args.contains(expected), "{expected} in {args}");
        }
    }

    #[test]
    fn a_windows_path_is_a_linux_path_in_the_container() {
        assert_eq!(container_path(r"C:\Users\me\x"), "/c/Users/me/x");
        assert_eq!(container_path(r"\\?\D:\a/b\c"), "/d/a/b/c");
        assert_eq!(container_path("/repo/.git"), "/repo/.git");
    }

    #[test]
    fn a_windows_task_is_mounted_and_translated() {
        let mounts = Mounts {
            volume: None,
            worktree: PathBuf::from(r"C:\Users\me\x.git\.magentos/worktrees\t-e1"),
            git_dir: PathBuf::from(r"C:\Users\me\x.git"),
            run_dir: PathBuf::from(r"C:\Users\me\x.git\.magentos/runs\a\t-e1"),
        };
        let args = run_args(
            &ExecutorConfig::default(),
            "magentos-t-e1",
            &mounts,
            &BTreeMap::new(),
            &None,
            "dev:1",
            None,
        )
        .join(" ");
        for expected in [
            r"--mount type=bind,source=C:\Users\me\x.git,target=/c/Users/me/x.git ",
            r"target=/c/Users/me/x.git/.magentos/runs/a/t-e1,readonly",
            "--workdir /c/Users/me/x.git/.magentos/worktrees/t-e1 ",
        ] {
            assert!(args.contains(expected), "{expected} in {args}");
        }

        let paths = PathMap::new(&[&mounts.worktree, &mounts.git_dir, &mounts.run_dir]);
        assert_eq!(
            paths.apply(r"--prompt-file=C:\Users\me\x.git\.magentos/runs\a\t-e1\prompt.md"),
            "--prompt-file=/c/Users/me/x.git/.magentos/runs/a/t-e1/prompt.md"
        );
        assert_eq!(paths.apply("--model=x"), "--model=x");
        let env = git_env(&mounts, &paths);
        assert!(env.contains(&(
            "GIT_WORK_TREE".to_owned(),
            "/c/Users/me/x.git/.magentos/worktrees/t-e1".to_owned()
        )));
        assert!(env.contains(&("GIT_COMMON_DIR".to_owned(), "/c/Users/me/x.git".to_owned())));
    }

    #[test]
    fn a_process_runs_through_docker_exec_with_its_variables_by_name() {
        let spec = Spec {
            program: "claude".to_owned(),
            args: vec!["-p".to_owned()],
            cwd: PathBuf::from("/w"),
            env: vec![("API_KEY".to_owned(), "secret".to_owned())],
            stdin: Some("prompt".to_owned()),
            ..Spec::default()
        };
        let wrapped = exec_spec("magentos-t-e1", &PathMap::default(), &[], spec);
        assert_eq!(wrapped.program, "docker");
        assert_eq!(
            wrapped.args,
            [
                "exec",
                "--interactive",
                "--workdir",
                "/w",
                "--env",
                "API_KEY",
                "magentos-t-e1",
                "claude",
                "-p"
            ]
        );
        assert!(
            !wrapped.args.iter().any(|arg| arg.contains("secret")),
            "no value on the command line"
        );
        assert_eq!(wrapped.env, [("API_KEY".to_owned(), "secret".to_owned())]);
        assert_eq!(wrapped.stdin.as_deref(), Some("prompt"));
    }
}
