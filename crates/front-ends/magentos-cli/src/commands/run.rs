//! `magentos run`: start coding-agent harnesses on the working copy's tasks.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use clap::Parser;
use magentos_runner::{
    agents::AgentCredentials,
    config::{CONFIG_FILE, Config},
    events::{Event, EventSink},
    session::{Retired, Shutdown},
    supervisor::{self, Settings},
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
    /// The runner configuration, `.magentos.toml` of the working copy by
    /// default.
    #[arg(long)]
    config: Option<PathBuf>,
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
    let project = ProjectFile::read(&args.dir)?.ok_or_else(|| {
        CliError::Context("no project here: run `magentos init` first".to_owned())
    })?;
    let config_path = args
        .config
        .clone()
        .unwrap_or_else(|| args.dir.join(CONFIG_FILE));
    let config = Config::load(&config_path).map_err(|error| context(&error))?;
    let agents = select_agents(
        AgentCredentials::read_all(&args.dir).map_err(|error| context(&error))?,
        &args,
        config.runner.agents,
    )?;
    let settings = Settings {
        root: working_copy_root(&args.dir)?,
        repository_id: project.repository_id,
        agents,
        config,
        max_tasks: args.max_tasks,
        user_agent: concat!("magentos-cli/", env!("CARGO_PKG_VERSION"), " runner").to_owned(),
    };

    let problems = supervisor::preflight(&settings);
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
