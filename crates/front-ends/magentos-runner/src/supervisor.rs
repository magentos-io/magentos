//! Starting the sessions: one per agent, after checking the setup and
//! cleaning up what an earlier run left behind.

use std::{path::PathBuf, sync::Arc, time::Duration};

use chrono::Utc;
use magentos_client::{TaskFilter, derived_key, idempotency_key};
use magentos_contracts::{
    RegisterRunnerHostRequest, ReleaseTaskRequest, RepositoryId, RunnerHostId, TaskListItem,
};
use tokio::{
    sync::{Semaphore, watch},
    task::JoinSet,
    time::sleep,
};

use crate::{
    agents::AgentCredentials,
    config::{Config, ConfigError, ExecutorKind},
    events::{EventSink, SessionEvent},
    git::{GitCredential, GitRepo, Worktree},
    harness::is_installed,
    retry::retry,
    session::{RECORD_FILE, Record, Retired, Session, Shared, Shutdown, client_for},
};

/// Time between two sessions' starts, so they do not all claim at once.
const STAGGER: Duration = Duration::from_secs(2);
/// Tasks asked per page when looking for leases left by an earlier run.
const PAGE: u32 = 100;

/// Everything a run needs.
pub struct Settings {
    /// The working copy.
    pub root: PathBuf,
    /// The repository it is, whose tasks the sessions claim.
    pub repository_id: RepositoryId,
    /// The agents to start, one session each.
    pub agents: Vec<AgentCredentials>,
    /// `.magentos.toml`.
    pub config: Config,
    /// Tasks each session handles before it stops; unlimited when `None`.
    pub max_tasks: Option<u32>,
    /// Sent with every API call.
    pub user_agent: String,
    /// The machine, which each session registers as its agent's host; none
    /// when the run does not report it.
    pub host: Option<HostReport>,
}

/// The runner host the sessions register.
#[derive(Clone, Debug)]
pub struct HostReport {
    /// The host's ID, kept between runs.
    pub id: RunnerHostId,
    /// What the host says about itself.
    pub request: RegisterRunnerHostRequest,
}

/// Lists what keeps `settings` from running, without changing anything.
pub fn preflight(settings: &Settings) -> Vec<String> {
    let mut problems = Vec::new();
    if !is_installed("git") {
        problems.push("git is not installed".to_owned());
    }
    if let Err(error) = settings.config.template(&settings.root) {
        problems.push(error.to_string());
    }
    if settings.agents.is_empty() {
        problems.push("no agent to start".to_owned());
    }
    let max_duration = settings.config.lease.max_duration.0;
    for agent in &settings.agents {
        match settings
            .config
            .harness_for(&agent.name, agent.harness.as_deref())
        {
            Ok(harness) => {
                let program = harness.command.first().map_or("", String::as_str);
                if !is_installed(program) {
                    problems.push(format!("{}: {program} is not installed", agent.name));
                }
            }
            Err(error) => problems.push(format!("{}: {error}", agent.name)),
        }
        if agent.expires_within(Utc::now(), max_duration) {
            problems.push(format!(
                "{}: its token expires within the maximum duration of a task; run `magentos \
                 agents enroll {}` again",
                agent.name, agent.name
            ));
        }
    }
    problems
}

/// What keeps the executor from running: for the Docker executor, Docker
/// and the image.
pub async fn executor_preflight(settings: &Settings) -> Vec<String> {
    match settings.config.runner.executor.kind {
        ExecutorKind::Host => Vec::new(),
        ExecutorKind::Docker => crate::executor::preflight(&settings.config.runner.executor).await,
    }
}

/// Runs one session per agent until each retires, and says why each did.
///
/// Sessions take no new task once `shutdown` says [`Shutdown::Drain`], and
/// give their tasks back at once on [`Shutdown::Abort`].
pub async fn run(
    settings: Settings,
    sink: Arc<dyn EventSink>,
    shutdown: watch::Receiver<Shutdown>,
) -> Result<Vec<(String, Retired)>, ConfigError> {
    let template = settings.config.template(&settings.root)?;
    let repo = GitRepo::new(settings.root.clone(), settings.config.runner.remote.clone());
    let permits = usize::try_from(settings.config.runner.max_parallel_checks).unwrap_or(1);
    let shared = Arc::new(Shared {
        repo,
        template,
        repository_id: settings.repository_id,
        checks_gate: Semaphore::new(permits.max(1)),
        sink,
        user_agent: settings.user_agent,
        max_tasks: settings.max_tasks,
        config: settings.config,
    });
    let host = settings.host;
    let mut sessions = Vec::new();
    for agent in settings.agents {
        let name = agent.name.clone();
        sessions.push((
            name,
            Session::new(shared.clone(), agent.clone(), shutdown.clone())?,
            agent,
        ));
    }

    let mut running = JoinSet::new();
    for (index, (name, session, agent)) in sessions.into_iter().enumerate() {
        let shared = shared.clone();
        let mut shutdown = shutdown.clone();
        let host = host.clone();
        running.spawn(async move {
            let delay = STAGGER * u32::try_from(index).unwrap_or(u32::MAX);
            tokio::select! {
                () = sleep(delay) => {}
                _ = shutdown.changed() => {}
            }
            if let Some(host) = &host {
                register_host(&shared, &agent, host).await;
            }
            recover(&shared, &agent).await;
            let retired = session.run().await;
            shared.emit(
                &name,
                SessionEvent::Retired {
                    reason: retired.to_string(),
                },
            );
            (name, retired)
        });
    }
    let mut retired = Vec::new();
    while let Some(joined) = running.join_next().await {
        if let Ok(outcome) = joined {
            retired.push(outcome);
        }
    }
    retired.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(retired)
}

/// Registers `host` as the machine `agent` runs on. A server without runner
/// hosts, or one that refuses, leaves the session working as before.
pub async fn register_host(shared: &Shared, agent: &AgentCredentials, host: &HostReport) {
    let api = match client_for(agent, &shared.user_agent) {
        Ok(api) => api,
        Err(error) => {
            shared.emit(
                &agent.name,
                SessionEvent::Warning {
                    message: format!("cannot register the runner host: {error}"),
                },
            );
            return;
        }
    };
    let key = idempotency_key(None, "runner-host");
    if let Err(error) = retry(None, || {
        api.register_runner_host(host.id, &host.request, &key)
    })
    .await
    {
        shared.emit(
            &agent.name,
            SessionEvent::Warning {
                message: format!("cannot register the runner host {}: {error}", host.id.0),
            },
        );
    }
}

/// Gives back the leases `agent` still holds on the repository's tasks, which
/// only an earlier run that stopped without cleaning up can have left: each
/// agent runs in one session at a time. What its worktree holds is pushed
/// first, so the work is not lost.
pub async fn recover(shared: &Shared, agent: &AgentCredentials) {
    let runs = shared.runs_dir(&agent.name);
    let record_path = runs.join(RECORD_FILE);
    let record: Option<Record> = tokio::fs::read(&record_path)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let held = match held_leases(shared, agent).await {
        Ok(held) => held,
        Err(message) => {
            shared.emit(
                &agent.name,
                SessionEvent::Warning {
                    message: format!("cannot look for leases left by an earlier run: {message}"),
                },
            );
            Vec::new()
        }
    };

    let api = client_for(agent, &shared.user_agent).ok();
    if let Some(record) = &record {
        let worktree = Worktree {
            path: record.worktree.clone(),
            branch: record.branch.clone(),
        };
        if worktree.path.exists() {
            let credential = api
                .as_ref()
                .and_then(|api| shared.git_credential(api, &agent.token));
            let pushed = save(shared, &worktree, &record.base_sha, credential.as_ref()).await;
            let head = worktree.head().await.ok();
            let delete_branch = pushed.is_some() && pushed == head;
            let _ = shared.repo.remove_worktree(&worktree, delete_branch).await;
        }
    }
    let Some(api) = api else {
        return;
    };
    for (task_id, epoch) in held {
        let key = derived_key(
            "runner-release",
            &[&task_id.0.to_string(), &epoch.to_string()],
        );
        let request = ReleaseTaskRequest { lease_epoch: epoch };
        match retry(None, || api.release_task(task_id, &request, &key)).await {
            Ok(_) => shared.emit(&agent.name, SessionEvent::Recovered { task_id, epoch }),
            Err(error) => shared.emit(
                &agent.name,
                SessionEvent::Warning {
                    message: format!(
                        "could not release {} left by an earlier run: {error}; its lease will \
                         lapse",
                        task_id.0
                    ),
                },
            ),
        }
    }
    let _ = tokio::fs::remove_file(record_path).await;
}

/// The live leases `agent` holds on the repository's tasks.
async fn held_leases(
    shared: &Shared,
    agent: &AgentCredentials,
) -> Result<Vec<(magentos_contracts::TaskId, i64)>, String> {
    let api = client_for(agent, &shared.user_agent).map_err(|error| error.to_string())?;
    let now = Utc::now();
    let mut held = Vec::new();
    for status in ["claimed", "running"] {
        let mut after = None;
        loop {
            let filter = TaskFilter {
                repository_id: Some(shared.repository_id),
                status: Some(status.to_owned()),
                after: after.clone(),
                limit: Some(PAGE),
                ..TaskFilter::default()
            };
            let page = retry(None, || api.list_tasks(&filter))
                .await
                .map_err(|error| error.to_string())?;
            held.extend(page.tasks.iter().filter_map(|item: &TaskListItem| {
                let lease = item.lease.as_ref()?;
                (lease.holder_id == agent.agent_id && lease.expires_at > now)
                    .then_some((item.task.id, lease.epoch))
            }));
            match page.next_after {
                Some(next) => after = Some(next),
                None => break,
            }
        }
    }
    Ok(held)
}

/// Commits what is left in `worktree` and pushes it, presenting `credential`
/// when there is one; returns the commit pushed, or `None` when there was
/// nothing to push or the push failed.
async fn save(
    shared: &Shared,
    worktree: &Worktree,
    base_sha: &str,
    credential: Option<&GitCredential>,
) -> Option<String> {
    if shared.config.runner.commit_leftovers && worktree.is_dirty().await.ok()? {
        let message = "Work in progress\n\nCommitted by magentos run after a run stopped.";
        worktree
            .commit_all(message, shared.config.runner.commit_hooks)
            .await
            .ok()?;
    }
    if worktree.commits_since(base_sha).await.ok()? == 0 {
        return None;
    }
    shared.repo.push(worktree, credential).await.ok()
}
