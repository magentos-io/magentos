//! `magentos run`: start coding-agent harnesses on the working copy's tasks,
//! or, with `--repository`, on a repository's tasks without a working copy.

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
    config::{CONFIG_FILE, Config, GitTransport},
    events::{Event, EventSink},
    git::GitCredential,
    host,
    session::client_for,
    session::{Retired, Shutdown},
    supervisor::{self, HostReport, Settings},
};
use tokio::sync::watch;

use crate::{error::CliError, workspace::ProjectFile};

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
    /// The runner configuration: `.magentos.toml` of the working copy by
    /// default, or, with `--repository`, of the repository's default branch.
    #[arg(long)]
    config: Option<PathBuf>,
    /// Run on this repository's tasks without a working copy: the runner
    /// keeps a bare clone in `--cache-dir`, fetched through the Magentos Git
    /// proxy with the agents' tokens.
    #[arg(long, value_name = "ID")]
    repository: Option<uuid::Uuid>,
    /// The bare clone `--repository` keeps;
    /// `~/.cache/magentos/runner/<id>.git` by default.
    #[arg(long, requires = "repository")]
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
    /// The working copy, which `magentos init` and `magentos agents enroll`
    /// prepared.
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
    let (root, repository_id, config) = match args.repository {
        Some(repository) => cached(&args, RepositoryId(repository), &enrolled).await?,
        None => {
            let project = ProjectFile::read(&args.dir)?.ok_or_else(|| {
                CliError::Context(
                    "no project here: run `magentos init` first, or name the repository with \
                     --repository"
                        .to_owned(),
                )
            })?;
            let config_path = args
                .config
                .clone()
                .unwrap_or_else(|| args.dir.join(CONFIG_FILE));
            let config = Config::load(&config_path).map_err(|error| context(&error))?;
            (working_copy_root(&args.dir)?, project.repository_id, config)
        }
    };
    let agents = select_agents(enrolled, &args, config.runner.agents)?;
    let host = host_report(&args, &config.runner.offer)?;
    let settings = Settings {
        root,
        repository_id,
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

/// Prepares the bare clone of `repository` and reads its configuration:
/// `--config`, or `.magentos.toml` of the default branch, or the defaults.
/// Its prompt template file is read from the default branch too.
async fn cached(
    args: &Args,
    repository: RepositoryId,
    enrolled: &[AgentCredentials],
) -> Result<(PathBuf, RepositoryId, Config), CliError> {
    let context = |error: &dyn std::fmt::Display| CliError::Context(error.to_string());
    // Any agent may fetch: the first one asked for, or enrolled.
    let agent = args
        .agent
        .first()
        .and_then(|name| enrolled.iter().find(|agent| agent.name == *name))
        .or_else(|| enrolled.first())
        .ok_or_else(|| {
            CliError::Context(
                "no agent enrolled in the agents directory: enroll one, or point --agents-dir \
                 at its files"
                    .to_owned(),
            )
        })?;
    let user_agent = concat!("magentos-cli/", env!("CARGO_PKG_VERSION"), " runner");
    let api = client_for(agent, user_agent).map_err(|error| context(&error))?;
    let credential =
        GitCredential::agent_token(api.git_remote_url(repository).as_str(), &agent.token);
    let dir = match &args.cache_dir {
        Some(dir) => dir.clone(),
        None => cache::default_dir(repository).ok_or_else(|| {
            CliError::Context("no home directory for the cache: give --cache-dir".to_owned())
        })?,
    };
    let head = cache::prepare(&dir, &credential).await.map_err(|error| {
        CliError::Context(format!(
            "cannot fetch the repository through the Git proxy as {}: {error}",
            agent.name
        ))
    })?;
    let mut config = match &args.config {
        Some(path) => Config::load(path).map_err(|error| context(&error))?,
        None => match cache::read_at(&dir, &head, CONFIG_FILE)
            .await
            .map_err(|error| context(&error))?
        {
            Some(text) => Config::parse(&text)
                .map_err(|error| CliError::Context(format!("{CONFIG_FILE}: {error}")))?,
            None => Config::default(),
        },
    };
    // The cache has no other remote, and holds no Git host credential.
    config.runner.git = GitTransport::Proxy;
    if config.prompt.template.is_none()
        && let Some(file) = config.prompt.template_file.clone()
    {
        let path = file.to_string_lossy().replace('\\', "/");
        let text = cache::read_at(&dir, &head, &path)
            .await
            .map_err(|error| context(&error))?
            .ok_or_else(|| {
                CliError::Context(format!("the default branch has no prompt template {path}"))
            })?;
        magentos_runner::prompt::validate(&text)
            .map_err(|error| CliError::Context(format!("{path}: {error}")))?;
        config.prompt.template = Some(text);
        config.prompt.template_file = None;
    }
    Ok((working_copy_root(&dir)?, repository, config))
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
    let mut request = host::detect();
    if let Some(name) = &args.host_name {
        request.name.clone_from(name);
    }
    request.hardware.extend(args.hardware.iter().cloned());
    request.capacity.extend(args.capacity.iter().cloned());
    request.software.extend(args.software.iter().cloned());
    request.offer.clone_from(offer);
    validate_register_runner_host(&request)
        .map_err(|error| CliError::Context(format!("the runner host: {error}")))?;
    Ok(Some(HostReport { id, request }))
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

/// The absolute path of the working copy, as Git can use it.
///
/// On Windows `canonicalize` answers a verbatim path (`\\?\C:\...`), which Git
/// refuses as the target of `git worktree add`, so the prefix is dropped when
/// the path is an ordinary drive path.
fn working_copy_root(dir: &Path) -> std::io::Result<PathBuf> {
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
    fn the_working_copy_root_is_a_path_git_accepts() {
        let root = working_copy_root(Path::new(".")).unwrap();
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
