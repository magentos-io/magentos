//! Starting the sessions: one per agent, after checking the setup and
//! cleaning up what an earlier run left behind.

use std::{path::PathBuf, sync::Arc, time::Duration};

use chrono::Utc;
use magentos_client::{TaskFilter, derived_key, idempotency_key};
use std::collections::BTreeMap;

use magentos_contracts::{
    AVAILABILITY_INTERVAL_SECONDS, AgentId, Quantity, RegisterRunnerHostRequest,
    ReleaseTaskRequest, ReportAvailabilityRequest, RepositoryId, RunnerHostId, SlotReport,
    TaskListItem,
};
use tokio::{
    sync::{Semaphore, watch},
    task::JoinSet,
    time::sleep,
};

use crate::{
    agents::AgentCredentials,
    cache::Repositories,
    config::{Config, ConfigError, ExecutorKind, Retention},
    events::{EventSink, SessionEvent},
    git::{GitCredential, GitRepo, Identity, Worktree},
    harness::is_installed,
    load,
    retry::retry,
    session::{RECORD_FILE, Record, Retired, Session, Shared, Shutdown, client_for, identity},
};

/// Time between two sessions' starts, so they do not all claim at once.
const STAGGER: Duration = Duration::from_secs(2);
/// The most cached repositories a host reports as warm.
const MAX_WARM_REPOSITORIES: usize = 64;
/// Tasks asked per page when looking for leases left by an earlier run.
const PAGE: u32 = 100;

/// Everything a run needs.
pub struct Settings {
    /// Where the repositories are cached, an absolute path.
    pub cache_dir: PathBuf,
    /// Where the sessions' records and logs go.
    pub state_dir: PathBuf,
    /// The only repository whose tasks the sessions claim; any when `None`.
    pub repository_id: Option<RepositoryId>,
    /// Where `<id>.git` repositories are fetched from instead of the Git
    /// proxy of the agent's API.
    pub git_base: Option<String>,
    /// The agents to start, one session each.
    pub agents: Vec<AgentCredentials>,
    /// The host's configuration.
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
    /// The host's identity key: it signs the key each attempt makes, so the
    /// server seals secrets only to a key a trusted host certified.
    pub key: Option<std::sync::Arc<magentos_crypto::HostKey>>,
}

/// Lists what keeps `settings` from running, without changing anything.
pub fn preflight(settings: &Settings) -> Vec<String> {
    let mut problems = Vec::new();
    if !is_installed("git") {
        problems.push("git is not installed".to_owned());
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
                // With the Docker executor the harness runs in the image, which
                // the executor's own preflight checks; the host needs no copy.
                let on_host = settings.config.runner.executor.kind == ExecutorKind::Host;
                if on_host && !is_installed(program) {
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
    let permits = usize::try_from(settings.config.runner.max_parallel_checks).unwrap_or(1);
    let shared = Arc::new(Shared {
        courier: Default::default(),
        repositories: Repositories::new(settings.cache_dir),
        state_dir: settings.state_dir,
        repository_id: settings.repository_id,
        git_base: settings.git_base,
        checks_gate: Semaphore::new(permits.max(1)),
        sink,
        user_agent: settings.user_agent,
        max_tasks: settings.max_tasks,
        host_key: settings.host.as_ref().and_then(|host| host.key.clone()),
        config: settings.config,
        slots: std::sync::Mutex::default(),
        live: std::sync::Mutex::default(),
    });
    // Before any session works in a clone.
    prune(&shared, &settings.agents).await;
    let host = settings.host;
    let agents_for_heartbeat = settings.agents.clone();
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
    let heartbeat = settings_host_heartbeat(&shared, host.as_ref(), &agents_for_heartbeat);
    let mut retired = Vec::new();
    while let Some(joined) = running.join_next().await {
        if let Ok(outcome) = joined {
            retired.push(outcome);
        }
    }
    if let Some(heartbeat) = heartbeat {
        heartbeat.abort();
    }
    retired.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(retired)
}

/// Deletes the clones unused for longer than `runner.cache_retention`,
/// unless they hold work that was not pushed. A clone no agent can fetch,
/// whose work cannot be checked, is kept.
pub async fn prune(shared: &Shared, agents: &[AgentCredentials]) {
    let Retention::For(retention) = shared.config.runner.cache_retention else {
        return;
    };
    let Some(first) = agents.first() else {
        return;
    };
    for repository_id in shared.repositories.cached() {
        let repo = shared.repositories.get(repository_id);
        if !repo.idle_for().await.is_ok_and(|idle| idle > retention.0) {
            continue;
        }
        // The agents may belong to different projects: any that reads it will do.
        let mut checked = Err("no agent can reach it".to_owned());
        for agent in agents {
            let Ok(api) = client_for(agent, &shared.user_agent) else {
                continue;
            };
            let credential = shared.git_credential(&api, &agent.token, repository_id);
            checked = repo
                .holds_unpushed_work(&credential)
                .await
                .map_err(|error| error.to_string());
            if checked.is_ok() {
                break;
            }
        }
        let kept = match checked {
            Ok(false) => match tokio::fs::remove_dir_all(repo.root()).await {
                Ok(()) => {
                    shared.emit(&first.name, SessionEvent::Pruned { repository_id });
                    continue;
                }
                Err(error) => error.to_string(),
            },
            Ok(true) => "it holds work that was not pushed".to_owned(),
            Err(error) => error,
        };
        shared.emit(
            &first.name,
            SessionEvent::Warning {
                message: format!("kept the unused clone {}: {kept}", repo.root().display()),
            },
        );
    }
}

/// Reports the host's availability every
/// [`AVAILABILITY_INTERVAL_SECONDS`] as the first agent, until the sessions
/// end; `None` without a host.
fn settings_host_heartbeat(
    shared: &Arc<Shared>,
    host: Option<&HostReport>,
    agents: &[AgentCredentials],
) -> Option<tokio::task::JoinHandle<()>> {
    let host = host?.clone();
    let mut agent = agents.first()?.clone();
    let agent_ids: Vec<AgentId> = agents.iter().map(|agent| agent.agent_id).collect();
    let shared = shared.clone();
    Some(tokio::spawn(async move {
        let interval = Duration::from_secs(u64::from(AVAILABILITY_INTERVAL_SECONDS));
        let mut failing = false;
        // Off once the server refused a report that carried it.
        let mut with_load = true;
        loop {
            sleep(interval).await;
            // The agent may have been enrolled again, with a new token.
            if let Ok(fresh) = AgentCredentials::read(&agent.file) {
                agent = fresh;
            }
            let mut report = availability(&shared, &host, &agent_ids);
            if with_load {
                report.load = load::measure().await;
            }
            let sent = match client_for(&agent, &shared.user_agent) {
                Ok(api) => {
                    let key = idempotency_key(None, "runner-availability");
                    let mut sent =
                        retry(None, || api.report_availability(host.id, &report, &key)).await;
                    // An older server refuses the field it does not know.
                    if !report.load.is_empty()
                        && sent
                            .as_ref()
                            .is_err_and(|error| matches!(error.http_status, Some(400 | 422)))
                    {
                        with_load = false;
                        report.load.clear();
                        let key = idempotency_key(None, "runner-availability");
                        sent =
                            retry(None, || api.report_availability(host.id, &report, &key)).await;
                    }
                    sent.map(drop).map_err(|error| error.to_string())
                }
                Err(error) => Err(error.to_string()),
            };
            match sent {
                Ok(()) => failing = false,
                // Once per outage, not every 30 seconds.
                Err(message) if !failing => {
                    failing = true;
                    shared.emit(
                        &agent.name,
                        SessionEvent::Warning {
                            message: format!("cannot report the host's availability: {message}"),
                        },
                    );
                }
                Err(_) => {}
            }
        }
    }))
}

/// What the host's slots are doing: one per agent, idle or on a task, and
/// the capacity the running tasks leave.
pub fn availability(
    shared: &Shared,
    host: &HostReport,
    agents: &[AgentId],
) -> ReportAvailabilityRequest {
    let occupied = shared.occupied();
    let mut held: BTreeMap<String, Quantity> = BTreeMap::new();
    for slot in occupied.values() {
        for (name, quantity) in &slot.reserved {
            let total = held.entry(name.clone()).or_default();
            *total = total.saturating_add(*quantity);
        }
    }
    let free_capacity = host
        .request
        .capacity
        .iter()
        .filter_map(|(name, total)| {
            let total = Quantity::parse(total)?;
            let used = held.get(name).copied().unwrap_or_default();
            Some((name.clone(), total.saturating_sub(used).to_string()))
        })
        .collect();
    ReportAvailabilityRequest {
        slots: agents
            .iter()
            .map(|agent| {
                let slot = occupied.get(agent);
                SlotReport {
                    agent_id: *agent,
                    task_id: slot.map(|slot| slot.task_id),
                    busy_until: slot.map(|slot| slot.busy_until),
                }
            })
            .collect(),
        free_capacity,
        warm_repositories: shared
            .repositories
            .cached()
            .into_iter()
            .take(MAX_WARM_REPOSITORIES)
            .collect(),
        // Measured by the caller, which may wait.
        load: BTreeMap::new(),
    }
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

/// Gives back the leases `agent` still holds on tasks, which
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
        let repo = shared.repositories.get(record.repository_id);
        let worktree = Worktree::at(record.worktree.clone(), record.branch.clone());
        if worktree.path.exists() {
            let credential = api
                .as_ref()
                .map(|api| shared.git_credential(api, &agent.token, record.repository_id));
            let identity = identity(repo.root(), agent).await;
            let pushed = match &credential {
                Some(credential) => {
                    let base_sha = &record.base_sha;
                    save(shared, &repo, &worktree, base_sha, &identity, credential).await
                }
                None => None,
            };
            let head = worktree.head().await.ok();
            let delete_branch = pushed.is_some() && pushed == head;
            let _ = repo.remove_worktree(&worktree, delete_branch).await;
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

/// The live leases `agent` holds, on any repository's tasks.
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

/// Commits what is left in `worktree` and pushes it; returns the commit
/// pushed, or `None` when there was nothing to push or the push failed.
async fn save(
    shared: &Shared,
    repo: &GitRepo,
    worktree: &Worktree,
    base_sha: &str,
    identity: &Identity,
    credential: &GitCredential,
) -> Option<String> {
    if shared.config.runner.commit_leftovers && worktree.is_dirty().await.ok()? {
        let message = "Work in progress\n\nCommitted by magentos run after a run stopped.";
        worktree
            .commit_all(message, shared.config.runner.commit_hooks, identity)
            .await
            .ok()?;
    }
    if worktree.commits_since(base_sha).await.ok()? == 0 {
        return None;
    }
    repo.push(worktree, base_sha, credential).await.ok()
}

#[cfg(test)]
mod tests {
    use magentos_contracts::TaskId;
    use uuid::Uuid;

    use super::*;
    use crate::{events::Event, session::Slot};

    struct Silent;

    impl EventSink for Silent {
        fn emit(&self, _event: Event) {}
    }

    #[test]
    fn availability_reports_every_slot_and_the_capacity_left() {
        let cache = std::env::temp_dir().join(format!("magentos-warm-{}", Uuid::new_v4()));
        let warm = RepositoryId(Uuid::new_v4());
        std::fs::create_dir_all(cache.join(format!("{}.git", warm.0))).unwrap();
        std::fs::write(cache.join(format!("{}.git/HEAD", warm.0)), "ref").unwrap();
        let shared = Shared {
            courier: Default::default(),
            repositories: Repositories::new(cache.clone()),
            config: Config::default(),
            state_dir: cache.clone(),
            repository_id: None,
            git_base: None,
            checks_gate: Semaphore::new(1),
            sink: Arc::new(Silent),
            user_agent: String::new(),
            max_tasks: None,
            host_key: None,
            slots: std::sync::Mutex::default(),
            live: std::sync::Mutex::default(),
        };
        let (busy, idle) = (AgentId(Uuid::new_v4()), AgentId(Uuid::new_v4()));
        let task = TaskId(Uuid::new_v4());
        let until = Utc::now();
        shared.occupy(
            busy,
            Some(Slot {
                task_id: task,
                busy_until: until,
                reserved: BTreeMap::from([("memory".to_owned(), Quantity::parse("6gib").unwrap())]),
            }),
        );
        let host = HostReport {
            id: RunnerHostId(Uuid::nil()),
            request: RegisterRunnerHostRequest {
                name: "h".to_owned(),
                capacity: BTreeMap::from([
                    ("memory".to_owned(), "16gib".to_owned()),
                    ("cpu".to_owned(), "8".to_owned()),
                ]),
                ..RegisterRunnerHostRequest::default()
            },
            key: None,
        };

        let report = availability(&shared, &host, &[busy, idle]);

        assert_eq!(report.slots[0].task_id, Some(task));
        assert_eq!(report.slots[0].busy_until, Some(until));
        assert_eq!(report.slots[1].task_id, None);
        assert_eq!(
            Quantity::parse(&report.free_capacity["memory"]),
            Quantity::parse("10gib")
        );
        assert_eq!(report.free_capacity["cpu"], "8");
        assert_eq!(report.warm_repositories, [warm]);
        std::fs::remove_dir_all(cache).unwrap();
        assert_eq!(
            magentos_contracts::validate_report_availability(&report),
            Ok(())
        );

        shared.occupy(busy, None);
        assert!(
            availability(&shared, &host, &[busy]).slots[0]
                .task_id
                .is_none()
        );
    }
}
