//! `magentos run`: start coding-agent harnesses on the tasks of the agents'
//! projects, cloning each task's repository through the Magentos Git proxy.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use clap::Parser;
use magentos_contracts::{RepositoryId, RunnerOffer, validate_register_runner_host};
use magentos_runner::{
    agents::{AGENTS_DIR, AgentCredentials},
    cache,
    config::{Config, ExecutorKind, HOST_CONFIG_FILE},
    events::{Event, EventSink},
    host,
    session::{Retired, Shutdown},
    supervisor::{self, HostReport, Settings},
};
use tokio::sync::watch;

use crate::error::CliError;

/// Arguments of `magentos run`.
#[derive(Debug, Parser)]
pub(crate) struct Args {
    /// How many enrolled agents to start; all of them by default, or
    /// `[runner] agents` of the configuration.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=32), conflicts_with = "agent")]
    agents: Option<u32>,
    /// Start this enrolled agent; repeat to start several.
    #[arg(long = "agent", value_name = "NAME")]
    agent: Vec<String>,
    /// The host's configuration; `.magentos/runner.toml` of `--dir` by
    /// default. Each repository's `.magentos.toml` adds its checks, prompt,
    /// and lease timings.
    /// A file named here must exist.
    #[arg(long, env = "MAGENTOS_RUNNER_CONFIG")]
    config: Option<PathBuf>,
    /// Claim only this repository's tasks; every repository of the agents'
    /// projects by default.
    #[arg(long, value_name = "ID")]
    repository: Option<uuid::Uuid>,
    /// Where the repositories are cloned, as bare `<id>.git` directories;
    /// `[runner] cache_dir` of the configuration, else the system's temporary
    /// directory with the Docker executor, else `~/.cache/magentos/runner`.
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Where the agents' credentials files are; `.magentos/agents` of
    /// `--dir` by default.
    #[arg(long)]
    agents_dir: Option<PathBuf>,
    /// The name the machine reports as its runner host; its host name by
    /// default.
    #[arg(long, value_name = "NAME")]
    host_name: Option<String>,
    /// A hardware fact of the host, such as `gpu=nvidia-l4`; replaces what
    /// was detected. Repeat for several.
    #[arg(long, value_name = "KEY=VALUE", value_parser = fact)]
    hardware: Vec<(String, String)>,
    /// A quantity the host's agents share, such as `memory=12gib`; replaces
    /// what was detected. Repeat for several.
    #[arg(long, value_name = "KEY=VALUE", value_parser = fact)]
    capacity: Vec<(String, String)>,
    /// An installed version, such as `rust=1.90`. Repeat for several.
    #[arg(long, value_name = "KEY=VALUE", value_parser = fact)]
    software: Vec<(String, String)>,
    /// Do not register this machine as a runner host.
    #[arg(long)]
    no_host: bool,
    /// Stop each session after this many tasks.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    max_tasks: Option<u32>,
    /// Check the setup and exit without claiming anything.
    #[arg(long)]
    check: bool,
    /// Where `magentos agents enroll` ran, holding the agents and the host's
    /// configuration.
    #[arg(long, default_value = ".")]
    dir: PathBuf,
}

/// Runs the sessions until they retire or the runner is stopped.
pub(crate) async fn run(args: Args) -> Result<(), CliError> {
    let context = |error: &dyn std::fmt::Display| CliError::Context(error.to_string());
    let agents_dir = args
        .agents_dir
        .clone()
        .unwrap_or_else(|| args.dir.join(AGENTS_DIR));
    let enrolled = AgentCredentials::read_dir(&agents_dir).map_err(|error| context(&error))?;
    let config = host_config(&args)?;
    let agents = select_agents(enrolled, &args, config.runner.agents)?;
    let host = host_report(&args, &config.runner.offer)?;
    let settings = Settings {
        cache_dir: cache_root(&args, &config)?,
        state_dir: host::default_state_dir().ok_or_else(|| {
            CliError::Context(
                "no home directory for the runner's state: set XDG_STATE_HOME".to_owned(),
            )
        })?,
        repository_id: args.repository.map(RepositoryId),
        git_base: None,
        agents,
        config,
        max_tasks: args.max_tasks,
        user_agent: concat!("magentos-cli/", env!("CARGO_PKG_VERSION"), " runner").to_owned(),
        host,
    };

    let mut problems = supervisor::preflight(&settings);
    problems.extend(supervisor::executor_preflight(&settings).await);
    if !problems.is_empty() {
        return Err(CliError::Context(format!(
            "the runner cannot start:\n  {}",
            problems.join("\n  ")
        )));
    }
    let names: Vec<&str> = settings
        .agents
        .iter()
        .map(|agent| agent.name.as_str())
        .collect();
    if args.check {
        println!("cache: {}", settings.cache_dir.display());
        println!("ready to run {}", names.join(", "));
        return Ok(());
    }
    println!(
        "running {}; Ctrl-C finishes the current tasks, twice gives them back",
        names.join(", ")
    );

    let width = names.iter().map(|name| name.len()).max().unwrap_or(0);
    let (stop, shutdown) = watch::channel(Shutdown::Run);
    tokio::spawn(watch_signals(stop));
    let sink = Arc::new(Lines {
        width,
        out: Mutex::new(std::io::stdout()),
    });
    let retired = supervisor::run(settings, sink, shutdown)
        .await
        .map_err(|error| context(&error))?;
    let failed: Vec<String> = retired
        .iter()
        .filter(|(_, why)| !matches!(why, Retired::Stopped | Retired::MaxTasks))
        .map(|(name, why)| format!("{name}: {why}"))
        .collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(CliError::Context(format!(
            "sessions stopped early:\n  {}",
            failed.join("\n  ")
        )))
    }
}

/// The host's configuration: `--config`, or `.magentos/runner.toml` of
/// `--dir`, or the defaults. Says what the file holds that is not used.
fn host_config(args: &Args) -> Result<Config, CliError> {
    let path = args
        .config
        .clone()
        .unwrap_or_else(|| args.dir.join(HOST_CONFIG_FILE));
    let loaded = if args.config.is_some() {
        Config::load_named(&path)
    } else {
        Config::load(&path)
    };
    let config =
        loaded.map_err(|error| CliError::Context(format!("{}: {error}", path.display())))?;
    if let Ok(text) = std::fs::read_to_string(&path) {
        for ignored in Config::ignored_in_host_file(&text) {
            eprintln!("warning: {}: ignored: {ignored}", path.display());
        }
    }
    Ok(config)
}

/// The directory of the caches, created, as an absolute path.
fn cache_root(args: &Args, config: &Config) -> Result<PathBuf, CliError> {
    let dir = match args.cache_dir.as_ref().or(config.runner.cache_dir.as_ref()) {
        Some(dir) => dir.clone(),
        None if config.runner.executor.kind == ExecutorKind::Docker => {
            std::env::temp_dir().join("magentos").join("runner")
        }
        None => cache::default_dir().ok_or_else(|| {
            CliError::Context("no home directory for the cache: give --cache-dir".to_owned())
        })?,
    };
    std::fs::create_dir_all(&dir)
        .and_then(|()| absolute(&dir))
        .map_err(|error| CliError::Context(format!("{}: {error}", dir.display())))
}

/// The runner host the sessions register: what was detected, with the
/// command line's facts on top, under the ID kept in the state directory.
fn host_report(args: &Args, offer: &RunnerOffer) -> Result<Option<HostReport>, CliError> {
    if args.no_host {
        return Ok(None);
    }
    let path = host::default_id_file().ok_or_else(|| {
        CliError::Context("no home directory for the host's ID: pass --no-host".to_owned())
    })?;
    let id = host::load_or_create_id(&path)
        .map_err(|error| CliError::Context(format!("{}: {error}", path.display())))?;
    let key_path = host::default_key_file().ok_or_else(|| {
        CliError::Context("no home directory for the host's key: pass --no-host".to_owned())
    })?;
    let key = host::load_or_create_key(&key_path)
        .map_err(|error| CliError::Context(format!("{}: {error}", key_path.display())))?;
    let mut request = host::detect();
    request.public_key = Some(
        key.public()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    );
    if let Some(name) = &args.host_name {
        request.name.clone_from(name);
    }
    request.hardware.extend(args.hardware.iter().cloned());
    request.capacity.extend(args.capacity.iter().cloned());
    request.software.extend(args.software.iter().cloned());
    request.offer.clone_from(offer);
    validate_register_runner_host(&request)
        .map_err(|error| CliError::Context(format!("the runner host: {error}")))?;
    Ok(Some(HostReport {
        id,
        request,
        key: Some(std::sync::Arc::new(key)),
    }))
}

/// Parses `key=value`.
fn fact(text: &str) -> Result<(String, String), String> {
    let (key, value) = text
        .split_once('=')
        .ok_or_else(|| format!("{text}: expected KEY=VALUE"))?;
    Ok((key.trim().to_owned(), value.trim().to_owned()))
}

/// The agents `args` asks for, among those enrolled.
fn select_agents(
    enrolled: Vec<AgentCredentials>,
    args: &Args,
    configured: Option<u32>,
) -> Result<Vec<AgentCredentials>, CliError> {
    if enrolled.is_empty() {
        return Err(CliError::Context(
            "no agent enrolled here: run `magentos agents enroll <name> --count <n> --harness \
             <harness>` first"
                .to_owned(),
        ));
    }
    if !args.agent.is_empty() {
        return args
            .agent
            .iter()
            .map(|name| {
                enrolled
                    .iter()
                    .find(|agent| agent.name == *name)
                    .cloned()
                    .ok_or_else(|| {
                        CliError::Context(format!(
                            "no agent {name} enrolled here: run `magentos agents enroll {name}`"
                        ))
                    })
            })
            .collect();
    }
    let Some(count) = args.agents.or(configured) else {
        return Ok(enrolled);
    };
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    if enrolled.len() < count {
        return Err(CliError::Context(format!(
            "{count} agents asked, {} enrolled: run `magentos agents enroll <name> --count \
             {count}`",
            enrolled.len()
        )));
    }
    Ok(enrolled.into_iter().take(count).collect())
}

/// Ctrl-C once drains, twice aborts, three times exits at once; a
/// termination signal aborts.
async fn watch_signals(stop: watch::Sender<Shutdown>) {
    #[cfg(unix)]
    let mut terminate =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    let mut presses = 0;
    loop {
        #[cfg(unix)]
        let terminated = async {
            match terminate.as_mut() {
                Some(signal) => signal.recv().await,
                None => std::future::pending().await,
            }
        };
        #[cfg(not(unix))]
        let terminated = std::future::pending::<Option<()>>();
        tokio::select! {
            pressed = tokio::signal::ctrl_c() => {
                if pressed.is_err() {
                    return;
                }
                presses += 1;
            }
            _ = terminated => presses = presses.max(2),
        }
        match presses {
            1 => {
                eprintln!("finishing the current tasks; Ctrl-C again gives them back");
                let _ = stop.send(Shutdown::Drain);
            }
            2 => {
                eprintln!("giving the tasks back; Ctrl-C again exits at once");
                let _ = stop.send(Shutdown::Abort);
            }
            _ => std::process::exit(130),
        }
    }
}

/// Prints one line per event.
struct Lines {
    width: usize,
    out: Mutex<std::io::Stdout>,
}

impl EventSink for Lines {
    fn emit(&self, event: Event) {
        let mut out = self
            .out
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // A closed terminal must not stop the sessions.
        let _ = writeln!(
            out,
            "{} {:width$}  {:9} {}",
            event.local_time(),
            event.agent,
            event.event.kind(),
            event.event,
            width = self.width
        );
    }
}

/// The absolute path of an existing directory, as Git can use it.
///
/// On Windows `canonicalize` answers a verbatim path (`\\?\C:\...`), which Git
/// refuses as the target of `git worktree add`, so the prefix is dropped when
/// the path is an ordinary drive path.
fn absolute(dir: &Path) -> std::io::Result<PathBuf> {
    dir.canonicalize()
        .map(|path| without_verbatim_prefix(&path))
}

fn without_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        // `\\?\UNC\server\share` has no drive form: keep it.
        Some(rest) if !rest.starts_with(r"UNC\") && rest.chars().nth(1) == Some(':') => {
            PathBuf::from(rest)
        }
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verbatim_drive_path_loses_its_prefix() {
        assert_eq!(
            without_verbatim_prefix(Path::new(r"\\?\C:\Users\a\repo")),
            PathBuf::from(r"C:\Users\a\repo")
        );
    }

    #[test]
    fn an_absolute_path_is_one_git_accepts() {
        let root = absolute(Path::new(".")).unwrap();
        assert!(root.is_absolute());
        assert!(!root.to_string_lossy().starts_with(r"\\?\"));
    }

    #[test]
    fn other_paths_are_kept() {
        for path in [r"\\?\UNC\server\share", r"C:\repo", "/home/a/repo"] {
            assert_eq!(
                without_verbatim_prefix(Path::new(path)),
                PathBuf::from(path)
            );
        }
    }
}
