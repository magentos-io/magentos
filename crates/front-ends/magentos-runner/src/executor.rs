//! Where the harness and the checks run: on the host, or in one Docker
//! container per task.
//!
//! A task container mounts the task's worktree, the repository's Git
//! directory (the worktree's commits go there), and the task's run directory
//! (its prompt), each at its own path, so Git finds them as it does on the
//! host. It runs as the runner's user and is limited to the capacity the task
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

/// A running task container.
#[derive(Clone, Debug)]
pub struct Container {
    name: String,
}

/// What a task container mounts.
#[derive(Clone, Debug)]
pub struct Mounts {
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
    ) -> Result<Self, String> {
        let name = format!("magentos-{slug}");
        // A container left by a crashed run of the same lease.
        let _ = docker(&["rm", "--force", &name]).await;
        let image = config
            .image
            .as_deref()
            .ok_or("runner.executor.image is not set")?;
        let args = run_args(config, &name, mounts, reserved, &user().await, image);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        docker(&args)
            .await
            .map_err(|error| format!("cannot start the task container: {error}"))?;
        Ok(Self { name })
    }

    /// The container's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `spec`, run in the container through `docker exec`.
    pub fn wrap(&self, spec: Spec) -> Spec {
        exec_spec(&self.name, spec)
    }

    /// Stops the container, giving its processes `timeout` seconds, and
    /// removes it.
    pub async fn stop(&self, timeout: u64) {
        let _ = docker(&["stop", "--time", &timeout.to_string(), &self.name]).await;
        let _ = docker(&["rm", "--force", &self.name]).await;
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
) -> Vec<String> {
    let path = |path: &Path| path.to_string_lossy().into_owned();
    let mut args: Vec<String> = ["run", "--detach", "--init", "--name", name]
        .map(str::to_owned)
        .to_vec();
    args.extend(["--label".to_owned(), "io.magentos.runner=task".to_owned()]);
    if let Some(user) = user {
        args.extend(["--user".to_owned(), user.clone()]);
    }
    for (source, mode) in [
        (&mounts.worktree, ""),
        (&mounts.git_dir, ""),
        (&mounts.run_dir, ":ro"),
    ] {
        let source = path(source);
        args.extend(["--volume".to_owned(), format!("{source}:{source}{mode}")]);
    }
    for mount in &config.mounts {
        args.extend(["--volume".to_owned(), mount.clone()]);
    }
    if let Some(network) = &config.network {
        args.extend(["--network".to_owned(), network.clone()]);
    }
    args.extend(limits(reserved));
    args.extend(["--workdir".to_owned(), path(&mounts.worktree)]);
    // Whatever the image's entrypoint, the container only waits for `exec`.
    args.extend(["--entrypoint".to_owned(), "sleep".to_owned()]);
    args.extend([image.to_owned(), "infinity".to_owned()]);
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

fn exec_spec(container: &str, spec: Spec) -> Spec {
    let mut args = vec!["exec".to_owned()];
    if spec.stdin.is_some() || spec.keep_stdin {
        args.push("--interactive".to_owned());
    }
    args.extend([
        "--workdir".to_owned(),
        spec.cwd.to_string_lossy().into_owned(),
    ]);
    for (name, _) in &spec.env {
        args.extend(["--env".to_owned(), name.clone()]);
    }
    args.push(container.to_owned());
    args.push(spec.program);
    args.extend(spec.args);
    Spec {
        program: "docker".to_owned(),
        args,
        // The `docker` command runs on the host; the worktree is there too.
        ..spec
    }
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
    let Some(image) = config.image.as_deref() else {
        return vec!["runner.executor.image is not set".to_owned()];
    };
    match docker(&["image", "inspect", "--format", "{{.Id}}", image]).await {
        Ok(_) => Vec::new(),
        Err(_) => vec![format!(
            "the image {image} is not on this host: run `docker pull {image}`"
        )],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quantity(text: &str) -> Quantity {
        Quantity::parse(text).unwrap()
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
    fn a_process_runs_through_docker_exec_with_its_variables_by_name() {
        let spec = Spec {
            program: "claude".to_owned(),
            args: vec!["-p".to_owned()],
            cwd: PathBuf::from("/w"),
            env: vec![("API_KEY".to_owned(), "secret".to_owned())],
            stdin: Some("prompt".to_owned()),
            ..Spec::default()
        };
        let wrapped = exec_spec("magentos-t-e1", spec);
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
