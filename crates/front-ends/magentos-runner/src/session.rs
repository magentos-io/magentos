//! One agent's session: claim a task, prepare its worktree, run the harness
//! and the checks, then propose the work or give the task back, and again.
//!
//! The [`Keeper`] watches over every step that takes time. While a step runs
//! it samples the session's activity, renews the lease when it is due, and
//! interrupts the step when the session idled, ran out of time, lost its
//! lease, or the runner is aborting. Every claimed task ends proposed,
//! released, or with a lease that lapses on its own.

use std::{
    collections::BTreeMap,
    fmt,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use chrono::{DateTime, Utc};
use magentos_client::{ApiClient, ClientError, derived_key, idempotency_key};
use magentos_contracts::{
    AgentId, AgentSignals, AttemptControl, AttemptPhase, CapabilityKey, ClaimedTask, Constraint,
    HeldLease, LoopEvent, LoopPin, NextTaskRequest, NextTaskResponse, OutputSource, PendingMessage,
    ProposeChangeRequest, ProposeTicketRequest, Quantity, ReleaseTaskRequest, RenewTaskRequest,
    RepositoryId, SubmitVerificationRequest, TaskDetailResponse, TaskId, TaskKind,
    VerificationSubmission, VerifiedChange, task_branch,
};
use magentos_domain::loop_def;
use rand::Rng;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Semaphore, watch},
    time::{Instant, sleep, sleep_until},
};

use crate::{
    activity::{ActivityProbe, Sample},
    agents::AgentCredentials,
    cache::{self, Repositories},
    checks::{self, run_checks},
    config::{CONFIG_FILE, Config, ConfigError, ExecutorKind, HarnessConfig, KeepWorktree},
    discussion::{self, Said},
    events::{Event, EventSink, SessionEvent},
    executor::{Container, Mounts},
    git::{GitCredential, GitError, GitRepo, Identity, Worktree, git},
    harness::{self, Launch},
    lease::{Decision, EXPIRY_MARGIN, Lease, Policy, StopReason},
    live::Live,
    messages::{Mailbox, tail_asks_for_reply, with_messages, with_questions},
    planning,
    process::Process,
    prompt,
    retry::retry,
    secrets::Redactor,
    secrets::TaskEnvironment,
    signals::{LeaseWatch, Signals},
    telemetry::{Metering, Reporter},
    verification,
};

/// Directory of the sessions' records and logs, in the state directory.
pub const RUNS_DIR: &str = "runs";
/// How long one API call may take before its outcome counts as unknown.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a harness or check gets to stop before it is killed.
const GRACE: Duration = Duration::from_secs(10);
/// A harness that dies sooner than this did not get to work.
const FAST_CRASH: Duration = Duration::from_secs(20);
/// Fast crashes in a row that retire a session: a missing program or a bad
/// configuration would otherwise spend the attempts of the whole backlog.
const CRASH_LOOP: u32 = 2;
/// Tasks in a row that could not be prepared that retire a session: a Git
/// proxy that is off would otherwise spend the attempts of the whole backlog.
const PREPARE_LOOP: u32 = 3;

/// Whether the runner keeps taking tasks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shutdown {
    /// Work as usual.
    Run,
    /// Take no new task; finish the current ones.
    Drain,
    /// Stop now: give the current tasks back.
    Abort,
}

/// Most rounds started only to deliver messages.
const MAX_REPLY_ROUNDS: u32 = 5;

/// Longest an attempt stays paused or at a gate before it releases the task.
const MAX_PAUSE: Duration = Duration::from_secs(60 * 60);

/// How often a paused attempt reads its controls again, signals or not.
const CONTROL_POLL: Duration = Duration::from_secs(5);

/// The least a discussion waits for the person's next message before it
/// ends: a person thinks, reads code, or steps away between messages.
const DISCUSSION_REPLY_WAIT: Duration = Duration::from_secs(30 * 60);

/// Most rounds of one discussion with a harness that starts afresh each time.
const MAX_DISCUSSION_ROUNDS: u32 = 100;
/// Shortest configured value taken for a credential in live output: shorter
/// ones are flags and levels, whose replacement would mangle the output.
const MIN_CREDENTIAL_LENGTH: usize = 12;

/// What every session shares.
pub struct Shared {
    /// What sessions fetch or prepare once for all: profiles, images.
    pub courier: crate::courier::Courier,
    /// The clones of the repositories worked on.
    pub repositories: Repositories,
    /// The host's configuration.
    pub config: Config,
    /// Where the sessions' records and logs go.
    pub state_dir: PathBuf,
    /// The only repository whose tasks the sessions claim; any when `None`.
    pub repository_id: Option<RepositoryId>,
    /// Where `<id>.git` repositories are fetched from instead of the Git
    /// proxy of the agent's API.
    pub git_base: Option<String>,
    /// Limits how many sessions run their checks at once.
    pub checks_gate: Semaphore,
    /// Where events go.
    pub sink: Arc<dyn EventSink>,
    /// Sent with every API call.
    pub user_agent: String,
    /// Tasks each session handles before it stops; unlimited when `None`.
    pub max_tasks: Option<u32>,
    /// The host's identity key, to certify the key of each attempt.
    pub host_key: Option<Arc<magentos_crypto::HostKey>>,
    /// What each agent's session works on, for the host's availability.
    pub slots: std::sync::Mutex<std::collections::HashMap<AgentId, Slot>>,
    /// The live feed of each agent's attempt, by agent name.
    pub live: std::sync::Mutex<std::collections::HashMap<String, Live>>,
}

/// What a session works on.
#[derive(Clone, Debug)]
pub struct Slot {
    /// The task.
    pub task_id: TaskId,
    /// The latest it may run: its claim plus the longest a task may take.
    pub busy_until: DateTime<Utc>,
    /// The capacity it holds on the host.
    pub reserved: BTreeMap<String, Quantity>,
}

impl Shared {
    /// Records what agent `agent`'s session works on; `None` once idle.
    pub fn occupy(&self, agent: AgentId, slot: Option<Slot>) {
        let mut slots = self
            .slots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match slot {
            Some(slot) => slots.insert(agent, slot),
            None => slots.remove(&agent),
        };
    }

    /// What each agent's session works on.
    pub fn occupied(&self) -> std::collections::HashMap<AgentId, Slot> {
        self.slots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The directory of agent `agent`'s records and logs.
    pub fn runs_dir(&self, agent: &str) -> PathBuf {
        self.state_dir.join(RUNS_DIR).join(agent)
    }

    /// What a session acting through `api` with `token` presents to fetch
    /// and push `repository`: the token, for the repository's remote on the
    /// Magentos Git proxy.
    pub fn git_credential(
        &self,
        api: &ApiClient,
        token: &str,
        repository: RepositoryId,
    ) -> GitCredential {
        let url = match &self.git_base {
            Some(base) => format!("{base}/{}.git", repository.0),
            None => api.git_remote_url(repository).to_string(),
        };
        GitCredential::agent_token(&url, token)
    }

    /// The live feed of the attempt agent `agent` works on.
    pub(crate) fn live_of(&self, agent: &str) -> Option<Live> {
        self.live
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(agent)
            .cloned()
    }

    fn watch_attempt(&self, agent: &str, live: Option<Live>) {
        let mut feeds = self
            .live
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match live {
            Some(live) => feeds.insert(agent.to_owned(), live),
            None => feeds.remove(agent),
        };
    }

    pub(crate) fn emit(&self, agent: &str, event: SessionEvent) {
        if let Some(live) = self.live_of(agent) {
            live.event(&event);
        }
        self.sink.emit(Event {
            agent: agent.to_owned(),
            at: Utc::now(),
            event,
        });
    }
}

/// The API client acting as `agent`.
pub fn client_for(agent: &AgentCredentials, user_agent: &str) -> Result<ApiClient, ClientError> {
    ApiClient::builder(agent.api_url.clone())
        .token(agent.token.clone())
        .user_agent(user_agent)
        .timeout(REQUEST_TIMEOUT)
        .build()
}

/// Who `agent`'s commits in the repository at `dir` are by.
pub(crate) async fn identity(dir: &Path, agent: &AgentCredentials) -> Identity {
    let email = format!("{}@agents.magentos.invalid", agent.agent_id.0);
    Identity::resolve(dir, &agent.name, &email).await
}

/// The task a session works on, as its record in the run directory: enough
/// for the next run to clean up after a crash.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Record {
    /// The task.
    pub task_id: TaskId,
    /// The lease epoch.
    pub lease_epoch: i64,
    /// The task's repository.
    pub repository_id: RepositoryId,
    /// The lease's branch.
    pub branch: String,
    /// The commit the task started from.
    pub base_sha: String,
    /// The worktree.
    pub worktree: PathBuf,
}

/// Name of the record file in an agent's run directory.
pub const RECORD_FILE: &str = "current.json";

/// Why a session stopped for good.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Retired {
    /// The runner is shutting down.
    Stopped,
    /// It handled `--max-tasks` tasks.
    MaxTasks,
    /// Its token expires before a task could be finished.
    TokenExpiring(String),
    /// The API refused its token.
    Unauthenticated,
    /// The harness kept dying at once.
    CrashLoop,
    /// Task after task could not be cloned or set up.
    Unprepared(String),
}

impl fmt::Display for Retired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => formatter.write_str("stopped"),
            Self::MaxTasks => formatter.write_str("handled its last task"),
            Self::TokenExpiring(at) => write!(
                formatter,
                "its token expires at {at}, before a task could be finished; enroll the agent \
                 again to renew it"
            ),
            Self::Unauthenticated => formatter.write_str(
                "the API refused its token, which expired or was revoked; enroll the agent again",
            ),
            Self::CrashLoop => formatter.write_str(
                "the harness died within seconds twice in a row; check its command and its log",
            ),
            Self::Unprepared(message) => write!(
                formatter,
                "{PREPARE_LOOP} tasks in a row could not be prepared: {message}"
            ),
        }
    }
}

/// One agent's session.
pub struct Session {
    shared: Arc<Shared>,
    credentials: AgentCredentials,
    harness: HarnessConfig,
    api: ApiClient,
    shutdown: watch::Receiver<Shutdown>,
    done: u32,
    fast_crashes: u32,
    unprepared: u32,
}

impl Session {
    /// A session for `credentials`, running the harness its profile names.
    pub fn new(
        shared: Arc<Shared>,
        credentials: AgentCredentials,
        shutdown: watch::Receiver<Shutdown>,
    ) -> Result<Self, ConfigError> {
        let harness = shared
            .config
            .harness_for(&credentials.name, credentials.harness.as_deref())?;
        let api = client_for(&credentials, &shared.user_agent)
            .map_err(|error| ConfigError::Invalid(format!("{}: {error}", credentials.name)))?;
        Ok(Self {
            shared,
            credentials,
            harness,
            api,
            shutdown,
            done: 0,
            fast_crashes: 0,
            unprepared: 0,
        })
    }

    fn emit(&self, event: SessionEvent) {
        self.shared.emit(&self.credentials.name, event);
    }

    /// The session's Git credential for `repository`, with its current token.
    fn git_credential(&self, repository: RepositoryId) -> GitCredential {
        self.shared
            .git_credential(&self.api, &self.credentials.token, repository)
    }

    /// Claims and works on tasks until the session retires.
    pub async fn run(mut self) -> Retired {
        self.emit(SessionEvent::Started {
            harness: self.credentials.harness.clone().unwrap_or_default(),
        });
        let poll = self.shared.config.runner.poll_interval.0;
        let mut waiting = false;
        let signals = Signals::follow(self.api.clone());
        let mut news = signals.subscribe();
        loop {
            if *self.shutdown.borrow() != Shutdown::Run {
                return Retired::Stopped;
            }
            if self.shared.max_tasks.is_some_and(|max| self.done >= max) {
                return Retired::MaxTasks;
            }
            if let Err(retired) = self.refresh() {
                return retired;
            }
            // Seen before asking, so work that appears meanwhile wakes the wait.
            let seen = news.borrow_and_update().clone();
            if seen.draining {
                waiting = false;
                self.pause_for_news(poll, &mut news, &seen).await;
                continue;
            }
            let key = idempotency_key(None, "runner-next");
            let request = NextTaskRequest {
                requested_lease_seconds: None,
                repository_id: self.shared.repository_id,
                proxied_repositories_only: true,
            };
            let sent = Instant::now();
            let sent_at = Utc::now();
            let api = self.api.clone();
            match retry(None, || api.next_task(&request, &key)).await {
                Err(error) if error.http_status == Some(401) => return Retired::Unauthenticated,
                Err(error) => {
                    self.emit(SessionEvent::Warning {
                        message: format!("cannot ask for a task: {error}"),
                    });
                    self.pause(poll).await;
                }
                Ok(NextTaskResponse { claimed: None }) => {
                    let wait = jitter(poll);
                    if !waiting {
                        self.emit(SessionEvent::Waiting { wait });
                        waiting = true;
                    }
                    self.pause_for_news(wait, &mut news, &seen).await;
                }
                Ok(NextTaskResponse {
                    claimed: Some(claimed),
                }) => {
                    waiting = false;
                    let outcome = self.work(claimed, sent, sent_at, signals.subscribe()).await;
                    self.done += 1;
                    if let Some(message) = outcome.unprepared {
                        self.unprepared += 1;
                        if self.unprepared >= PREPARE_LOOP {
                            return Retired::Unprepared(message);
                        }
                        if self.shared.max_tasks.is_none_or(|max| self.done < max) {
                            self.pause(poll).await;
                        }
                    } else {
                        self.unprepared = 0;
                    }
                    if outcome.fast_crash {
                        self.fast_crashes += 1;
                        if self.fast_crashes >= CRASH_LOOP {
                            return Retired::CrashLoop;
                        }
                    } else {
                        self.fast_crashes = 0;
                    }
                }
            }
        }
    }

    /// Reads the agent file again, so a renewed token is used, and refuses to
    /// claim with a token that would expire mid-task.
    fn refresh(&mut self) -> Result<(), Retired> {
        match AgentCredentials::read(&self.credentials.file) {
            Ok(fresh) if fresh.token != self.credentials.token => {
                if let Ok(api) = client_for(&fresh, &self.shared.user_agent) {
                    self.api = api;
                    self.credentials = fresh;
                }
            }
            Ok(_) => {}
            Err(error) => self.emit(SessionEvent::Warning {
                message: error.to_string(),
            }),
        }
        let max_duration = self.shared.config.lease.max_duration.0;
        if self.credentials.expires_within(Utc::now(), max_duration) {
            let at = self
                .credentials
                .token_expires_at
                .map(|at| at.to_rfc3339())
                .unwrap_or_default();
            return Err(Retired::TokenExpiring(at));
        }
        Ok(())
    }

    /// Waits `wait`, or less when the runner shuts down.
    async fn pause(&mut self, wait: Duration) {
        tokio::select! {
            () = sleep(wait) => {}
            _ = self.shutdown.changed() => {}
        }
    }

    /// Waits `wait`, or less when the runner shuts down or the signals say
    /// the work or the drain changed since `seen`.
    async fn pause_for_news(
        &mut self,
        wait: Duration,
        news: &mut watch::Receiver<AgentSignals>,
        seen: &AgentSignals,
    ) {
        let relevant = news.wait_for(|now| {
            now.draining != seen.draining
                || (!now.draining && now.ready_revision != seen.ready_revision)
        });
        let woken = tokio::select! {
            () = sleep(wait) => false,
            _ = self.shutdown.changed() => false,
            Ok(_) = relevant => true,
        };
        if woken {
            // Sessions told of the same work do not all ask at once.
            sleep(jitter(Duration::from_millis(500))).await;
        }
    }

    async fn work(
        &mut self,
        claimed: ClaimedTask,
        sent: Instant,
        sent_at: DateTime<Utc>,
        signals: watch::Receiver<AgentSignals>,
    ) -> Outcome {
        let detail = claimed.task;
        let attempt_loop = claimed.attempt_loop;
        let lease = Lease::granted(&claimed.lease, sent, sent_at);
        let task_id = detail.task.id;
        let (live, feed) = Live::spawn(
            self.api.clone(),
            task_id,
            lease.epoch,
            self.shared.config.runner.live_output,
            self.redactor(&TaskEnvironment::default(), None),
        );
        self.shared
            .watch_attempt(&self.credentials.name, Some(live));
        self.emit(SessionEvent::Claimed {
            task_id,
            title: detail.task.title.clone(),
            epoch: lease.epoch,
            lease: lease.expires_at.saturating_duration_since(Instant::now()),
        });
        let slug = format!("{}-e{}", task_id.0, lease.epoch);
        let (reporter, delivery) = if self.shared.config.runner.telemetry {
            Reporter::spawn(self.api.clone())
        } else {
            Reporter::disabled()
        };
        let task = Task {
            id: task_id,
            epoch: lease.epoch,
            branch: task_branch(task_id, lease.epoch),
            base_sha: detail.task.base_sha.clone(),
            run_dir: self.shared.runs_dir(&self.credentials.name).join(&slug),
            slug,
            detail,
            reporter,
            attempt_loop,
        };
        self.shared.occupy(
            self.credentials.agent_id,
            Some(Slot {
                task_id,
                busy_until: sent_at
                    + chrono::Duration::from_std(self.shared.config.lease.max_duration.0)
                        .unwrap_or_default(),
                reserved: reservation(&task.detail.requirements),
            }),
        );
        let mut keeper = Keeper {
            api: self.api.clone(),
            shared: self.shared.clone(),
            agent: self.credentials.name.clone(),
            task_id,
            policy: Policy::from(&self.shared.config.lease),
            lease,
            claimed_at: sent,
            last_activity: sent,
            probe: ActivityProbe::default(),
            shutdown: self.shutdown.clone(),
            signals,
            lease_watch: LeaseWatch::default(),
            listening: true,
        };

        let mut unprepared = None;
        let preparing = task.started(AttemptPhase::Prepare);
        let prepared = keeper.guard(self.prepare(&task), Watch::busy()).await;
        task.phase(
            AttemptPhase::Prepare,
            preparing,
            matches!(prepared, Ok(Ok(_))),
        );
        let mut ended: Option<Container> = None;
        let (checkout, finish) = match prepared {
            Err(interrupt) => (None, Finish::from(interrupt)),
            Ok(Err(message)) => {
                unprepared = Some(message.clone());
                (None, Finish::release(message))
            }
            Ok(Ok(checkout)) => {
                // The repository may time its leases differently.
                keeper.policy = Policy::from(&checkout.config.lease);
                let deadline = keeper
                    .lease
                    .expires_at
                    .checked_sub(EXPIRY_MARGIN)
                    .unwrap_or_else(Instant::now);
                let fetched = keeper
                    .guard(self.fetch_secrets(&task, deadline), Watch::busy())
                    .await;
                let finish = match fetched {
                    Err(interrupt) => Finish::from(interrupt),
                    Ok(Err(message)) => Finish::release(message),
                    Ok(Ok(secrets)) => {
                        if let Some(live) = self.shared.live_of(&self.credentials.name) {
                            live.redact_with(self.redactor(&secrets, Some(&checkout.config)));
                        }
                        self.warn_overridden(&checkout.config, &secrets);
                        let started = keeper
                            .guard(self.container(&task, &checkout), Watch::busy())
                            .await;
                        match started {
                            Err(interrupt) => Finish::from(interrupt),
                            Ok(Err(message)) => Finish::release(message),
                            Ok(Ok(container)) => {
                                let finish = if task.discussion() {
                                    self.discuss(&mut keeper, &task, &checkout, container.as_ref())
                                        .await
                                } else if let Some(change) = task.verifies() {
                                    self.verify(
                                        &mut keeper,
                                        &task,
                                        &checkout,
                                        &secrets,
                                        container.as_ref(),
                                        change,
                                    )
                                    .await
                                } else {
                                    self.develop(
                                        &mut keeper,
                                        &task,
                                        &checkout,
                                        &secrets,
                                        container.as_ref(),
                                    )
                                    .await
                                };
                                // A clone made in the container is published
                                // from it: it stops once the task is over.
                                if checkout.worktree.is_remote() {
                                    ended = container.clone();
                                } else if let Some(container) = &container {
                                    let timeout = self.shared.config.runner.executor.stop_timeout.0;
                                    container.stop(timeout.as_secs()).await;
                                }
                                finish
                            }
                        }
                    }
                };
                (Some(checkout), finish)
            }
        };
        let fast_crash = matches!(
            finish,
            Finish::Release {
                fast_crash: true,
                ..
            }
        );
        self.finish(&mut keeper, &task, checkout.as_ref(), finish)
            .await;
        if let Some(container) = ended {
            let timeout = self.shared.config.runner.executor.stop_timeout.0;
            container.stop(timeout.as_secs()).await;
        }
        self.shared.occupy(self.credentials.agent_id, None);
        self.shared.watch_attempt(&self.credentials.name, None);
        feed.finish().await;
        let dropped = task.reporter.dropped();
        drop(task);
        delivery.drain().await;
        if dropped > 0 {
            self.emit(SessionEvent::Warning {
                message: format!("{dropped} reports to analytics were dropped: too many at once"),
            });
        }
        Outcome {
            fast_crash,
            unprepared,
        }
    }

    /// Clones or fetches the task's repository, reads how its tasks are
    /// worked on, and creates the task's worktree.
    async fn prepare(&self, task: &Task) -> Result<Checkout, String> {
        let failed = |what: &str, error: &dyn fmt::Display| format!("{what}: {error}");
        let repository_id = task.detail.repository.id;
        let repo = self.shared.repositories.get(repository_id);
        let path = repo
            .root()
            .join(&self.shared.config.runner.worktree_dir)
            .join(&task.slug);
        let credential = self.git_credential(repository_id);
        tokio::fs::create_dir_all(&task.run_dir)
            .await
            .map_err(|error| failed("cannot create the run directory", &error))?;
        let detail = serde_json::to_vec_pretty(&task.detail).unwrap_or_default();
        tokio::fs::write(task.run_dir.join("task.json"), detail)
            .await
            .map_err(|error| failed("cannot write task.json", &error))?;
        let record = Record {
            task_id: task.id,
            lease_epoch: task.epoch,
            repository_id,
            branch: task.branch.clone(),
            base_sha: task.base_sha.clone(),
            worktree: path.clone(),
        };
        let record_path = self
            .shared
            .runs_dir(&self.credentials.name)
            .join(RECORD_FILE);
        tokio::fs::write(
            &record_path,
            serde_json::to_vec_pretty(&record).unwrap_or_default(),
        )
        .await
        .map_err(|error| failed("cannot write the session record", &error))?;
        let fetching = task.started(AttemptPhase::Clone);
        let fetched = async {
            let head = repo.sync(&credential).await?;
            repo.fetch_commit(&task.base_sha, &credential).await?;
            if let Some(change) = task.verifies() {
                repo.fetch_commit(&change.commit_sha, &credential).await?;
            }
            Ok::<_, GitError>(head)
        }
        .await;
        task.phase(AttemptPhase::Clone, fetching, fetched.is_ok());
        let head = fetched.map_err(|error| failed("cannot fetch the repository", &error))?;
        let project = cache::project(&self.shared.config, repo.root(), &head)
            .await
            .map_err(|error| failed("cannot read the repository's configuration", &error))?;
        if !project.ignored.is_empty() {
            self.emit(SessionEvent::Warning {
                message: format!(
                    "ignored in the repository's {CONFIG_FILE}, which the host decides: {}",
                    project.ignored.join(", ")
                ),
            });
        }
        // A test and a review look at the change's own commit.
        let start = task
            .verifies()
            .map_or(task.base_sha.as_str(), |change| change.commit_sha.as_str());
        let mut config = project.config;
        let in_container = self.shared.config.runner.executor.kind != ExecutorKind::Host;
        // With a container, the clone is made in it, later: what the kit and
        // the checks read comes from the commit in the cache.
        let (worktree, files_dir, facts) = if in_container {
            let files_dir = task.run_dir.join("tree");
            repo.snapshot_top(start, &files_dir)
                .await
                .map_err(|error| failed("cannot read the repository's files", &error))?;
            let paths = repo
                .tree_paths(start)
                .await
                .map_err(|error| failed("cannot read the repository's files", &error))?;
            (
                crate::git::Worktree::in_container(task.branch.clone()),
                files_dir,
                crate::kit::facts_from_paths(&paths),
            )
        } else {
            let worktree = repo
                .add_worktree(&path, &task.branch, start)
                .await
                .map_err(|error| failed("cannot create the worktree", &error))?;
            let facts = crate::kit::facts_of(&worktree.path).await;
            (worktree.clone(), worktree.path, facts)
        };
        let tools_root = self.shared.state_dir.join("tools");
        let mut kit = crate::kit::KitRun::resolve(
            &self.api,
            &self.shared.courier,
            repository_id,
            facts,
            &config.kit,
            in_container,
        )
        .await?;
        if let Some(kit) = kit.as_mut() {
            kit.prepare_all(&tools_root).await?;
            config.checks = kit.all_checks(&files_dir, &config.checks, &tools_root);
            self.emit(SessionEvent::Warning {
                message: format!(
                    "the kit {} runs this task in {} mode{}",
                    kit.pack(),
                    kit.mode().as_str(),
                    if kit.ignored().is_empty() {
                        String::new()
                    } else {
                        format!("; ignored: {}", kit.ignored().join("; "))
                    }
                ),
            });
        }
        if config.checks.is_empty() {
            // Nothing says how to build and test, and the harness may only run
            // the checks it is given: use what the repository's files suggest
            // (`mvn verify` for a `pom.xml`), so the work is built and tested.
            config.checks = verification::preset_checks(&files_dir);
            if !config.checks.is_empty() {
                self.emit(SessionEvent::Warning {
                    message: format!(
                        "no [[checks]] in {CONFIG_FILE} and no kit: running {} from the repository's files",
                        config.checks
                            .iter()
                            .map(|check| check.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
            }
        }
        Ok(Checkout {
            identity: identity(repo.root(), &self.credentials).await,
            repo,
            worktree,
            config,
            template: project.template,
            kit,
            tools_root,
            files_dir,
        })
    }

    /// Reads what the task receives, which lives in memory only: one call for
    /// the parcel, with the secrets sealed to a key made for this attempt, so
    /// that the token alone, used from another machine, opens nothing
    /// (ADR 0018, 0019). An API older than parcels is asked for the
    /// environment, and an older one still for secrets alone.
    async fn fetch_secrets(
        &self,
        task: &Task,
        deadline: Instant,
    ) -> Result<TaskEnvironment, String> {
        let api = self.api.clone();
        let key = magentos_crypto::RecipientKey::generate();
        let recipient = key
            .public()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let signature = self.shared.host_key.as_ref().map(|host| {
            let message = magentos_contracts::recipient_message(task.id, task.epoch, &recipient);
            host.sign(&message)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        });
        match retry(Some(deadline), || {
            api.task_parcel(task.id, task.epoch, Some(&recipient), signature.as_deref())
        })
        .await
        {
            Ok(parcel) => return open_parcel(task, &key, parcel),
            Err(error) if error.http_status == Some(404) && error.code != "NOT_FOUND" => {}
            Err(error) => return Err(format!("cannot read the task's parcel: {error}")),
        }
        match retry(Some(deadline), || api.task_environment(task.id, task.epoch)).await {
            Ok(response) => {
                return Ok(TaskEnvironment::with_variables(
                    response.variables,
                    response.secrets,
                ));
            }
            Err(error) if error.http_status == Some(404) && error.code != "NOT_FOUND" => {}
            Err(error) if error.code == "SECRETS_DISABLED" => {
                return Ok(TaskEnvironment::default());
            }
            Err(error) => return Err(format!("cannot read the task's environment: {error}")),
        }
        match retry(Some(deadline), || api.task_secrets(task.id, task.epoch)).await {
            Ok(response) => Ok(TaskEnvironment::new(response.secrets)),
            Err(error) if error.code == "SECRETS_DISABLED" => Ok(TaskEnvironment::default()),
            Err(error) if error.http_status == Some(404) && error.code != "NOT_FOUND" => {
                Ok(TaskEnvironment::default())
            }
            Err(error) => Err(format!("cannot read the task's secrets: {error}")),
        }
    }

    /// Writes the task's approved skills into the worktree, when the host's
    /// profile of the harness names where it looks for them. Skills help and
    /// are not required: an API that has none, or a failure, leaves the task
    /// to go on without them, and says so.
    async fn deliver_skills(
        &self,
        task: &Task,
        worktree: &crate::git::Worktree,
        parcel: &TaskEnvironment,
    ) {
        let Some(dir) = self.harness.skills_dir.as_deref() else {
            return;
        };
        let api = self.api.clone();
        // The parcel carried them, or did not and they are asked for alone.
        let from_parcel = parcel
            .skills()
            .map(|skills| magentos_contracts::TaskSkillsResponse {
                skills: skills.to_vec(),
            });
        let received = match match from_parcel {
            Some(received) => Ok(received),
            None => retry(None, || api.task_skills(task.id, task.epoch)).await,
        } {
            Ok(received) => received,
            // An API older than skills.
            Err(error) if error.http_status == Some(404) && error.code != "NOT_FOUND" => return,
            Err(error) => {
                self.emit(SessionEvent::Warning {
                    message: format!(
                        "cannot read the task's skills, going on without them: {error}"
                    ),
                });
                return;
            }
        };
        if received.skills.is_empty() {
            return;
        }
        let installed = match worktree.container().filter(|_| worktree.is_remote()) {
            // Written beside the task, in a repository of their own so that
            // Git can ignore them, then copied into the container's clone.
            Some(container) => {
                let stage = task.run_dir.join("skills-stage");
                let _ = tokio::fs::remove_dir_all(&stage).await;
                let staged = async {
                    tokio::fs::create_dir_all(&stage)
                        .await
                        .map_err(|error| error.to_string())?;
                    crate::git::git(&stage, &["init", "--quiet"])
                        .await
                        .map_err(|error| error.to_string())?;
                    crate::skills::install(&stage, dir, &received.skills)
                        .await
                        .map_err(|error| error.to_string())?;
                    let top = dir.trim_matches('/').split('/').next().unwrap_or(dir);
                    container
                        .copy_in(
                            &stage.join(top),
                            &format!("{}/", crate::executor::WORKSPACE),
                        )
                        .await?;
                    let exclude =
                        format!("echo '/{}/' >> .git/info/exclude", dir.trim_matches('/'));
                    container
                        .run(crate::executor::WORKSPACE, &[], "sh", &["-c", &exclude])
                        .await
                        .map(|_| ())
                }
                .await;
                let _ = tokio::fs::remove_dir_all(&stage).await;
                staged
            }
            None => crate::skills::install(&worktree.path, dir, &received.skills)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string()),
        };
        if let Err(error) = installed {
            self.emit(SessionEvent::Warning {
                message: format!("cannot write the task's skills, going on without them: {error}"),
            });
        }
    }

    /// The preamble of the task's instructions, empty when it has none.
    /// Unlike skills they are required: `Err` says why the task goes back. An
    /// API older than instructions has none to give.
    async fn read_instructions(&self, task: &Task) -> Result<String, String> {
        let api = self.api.clone();
        let received = match retry(None, || api.task_instructions(task.id, task.epoch)).await {
            Ok(received) => received,
            Err(error) if error.http_status == Some(404) && error.code != "NOT_FOUND" => {
                self.emit(SessionEvent::Warning {
                    message: "the API serves no instructions; the prompt goes without them"
                        .to_owned(),
                });
                return Ok(String::new());
            }
            Err(error) => return Err(format!("cannot read the task's instructions: {error}")),
        };
        let preamble = crate::instructions::preamble(&received)?;
        if !received.instructions.is_empty() {
            self.emit(SessionEvent::Instructions {
                blocks: received
                    .instructions
                    .iter()
                    .map(|block| format!("{}@{}", block.name, block.version))
                    .collect(),
            });
        }
        Ok(preamble)
    }

    /// What is kept out of the output that leaves the host: the task's
    /// secrets, the agent's token, and configured variables long enough to
    /// be credentials.
    fn redactor(&self, secrets: &TaskEnvironment, config: Option<&Config>) -> Redactor {
        let configured = self
            .harness
            .env
            .iter()
            .chain(
                config
                    .into_iter()
                    .flat_map(|config| config.checks.iter().flat_map(|check| &check.env)),
            )
            .filter(|(_, value)| value.len() >= MIN_CREDENTIAL_LENGTH)
            .map(|(name, value)| (name.as_str(), value.as_str()));
        secrets
            .redactor()
            .with_values(configured.chain([("MAGENTOS_TOKEN", self.credentials.token.as_str())]))
    }

    /// Says which variables of the configuration a secret replaces, by name.
    fn warn_overridden(&self, config: &Config, secrets: &TaskEnvironment) {
        let configured = |name: &str| {
            self.harness.env.contains_key(name)
                || config
                    .checks
                    .iter()
                    .any(|check| check.env.contains_key(name))
        };
        let overridden: Vec<&str> = secrets.names().filter(|name| configured(name)).collect();
        if !overridden.is_empty() {
            self.emit(SessionEvent::Warning {
                message: format!(
                    "the task's secrets replace configured variables: {}",
                    overridden.join(", ")
                ),
            });
        }
    }

    /// The task's container with the Docker executor, limited to the
    /// capacity the task reserves; `None` on the host.
    async fn container(
        &self,
        task: &Task,
        checkout: &Checkout,
    ) -> Result<Option<Container>, String> {
        let worktree = &checkout.worktree;
        let config = &self.shared.config.runner.executor;
        if config.kind == ExecutorKind::Host {
            return Ok(None);
        }
        let mounts = if worktree.is_remote() {
            Mounts {
                volume: Some(crate::executor::Volume {
                    name: format!("magentos-ws-{}", task.slug),
                    cache: checkout.repo.root().to_owned(),
                }),
                worktree: worktree.path.clone(),
                git_dir: PathBuf::new(),
                run_dir: task.run_dir.clone(),
            }
        } else {
            let git_dir = git(
                &worktree.path,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )
            .await
            .map_err(|error| error.to_string())?;
            Mounts {
                volume: None,
                worktree: worktree.path.clone(),
                git_dir: PathBuf::from(git_dir.trim()),
                run_dir: task.run_dir.clone(),
            }
        };
        let reserved = reservation(&task.detail.requirements);
        let hardening = checkout
            .kit
            .as_ref()
            .map(|kit| kit.hardening(Some(&checkout.tools_root), &config.images));
        if let Some(image) = hardening
            .as_ref()
            .and_then(|hardening| hardening.image.as_deref())
            .or(config.image.as_deref())
        {
            self.shared.courier.ensure_image(image).await?;
        }
        if let Some(volume) = &mounts.volume {
            Container::reset_volume(&volume.name).await;
        }
        let mut container =
            Container::start(config, &task.slug, &mounts, &reserved, hardening.as_ref()).await?;
        if let Some(kit) = &checkout.kit {
            container.add_tools(&kit.tool_dirs()).await;
            // Each other pack of a repository in several languages runs in
            // a container of its own image, over the same worktree.
            for (index, other) in kit.also().iter().enumerate() {
                let slug = format!("{}-p{}", task.slug, index + 1);
                let hardening = other.hardening(Some(&checkout.tools_root), &config.images);
                if let Some(image) = hardening.image.as_deref()
                    && let Err(error) = self.shared.courier.ensure_image(image).await
                {
                    container.stop(config.stop_timeout.0.as_secs()).await;
                    return Err(error);
                }
                let mut sidecar =
                    match Container::start(config, &slug, &mounts, &reserved, Some(&hardening))
                        .await
                    {
                        Ok(sidecar) => sidecar,
                        Err(error) => {
                            container.stop(config.stop_timeout.0.as_secs()).await;
                            return Err(error);
                        }
                    };
                sidecar.add_tools(&other.tool_dirs()).await;
                container.add_sidecar(sidecar);
            }
        }
        if worktree.is_remote() {
            let start = task
                .verifies()
                .map_or(task.base_sha.as_str(), |change| change.commit_sha.as_str());
            if let Err(error) = container
                .clone_workspace(checkout.repo.root(), &task.branch, start)
                .await
            {
                container.stop(config.stop_timeout.0.as_secs()).await;
                return Err(error);
            }
            worktree.attach(container.clone());
        }
        self.emit(SessionEvent::ContainerStarted {
            name: container.name().to_owned(),
        });
        for name in container.sidecar_names() {
            self.emit(SessionEvent::ContainerStarted {
                name: name.to_owned(),
            });
        }
        Ok(Some(container))
    }

    /// Runs the harness, then the checks, once more per fix round while the
    /// checks fail.
    async fn develop(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: &Checkout,
        secrets: &TaskEnvironment,
        container: Option<&Container>,
    ) -> Finish {
        let worktree = &checkout.worktree;
        let config = &checkout.config;
        let checks = config.checks.as_slice();
        let task_id = task.id.0.to_string();
        let preamble = match self.read_instructions(task).await {
            Ok(preamble) => preamble,
            Err(reason) => return Finish::release(reason),
        };
        self.deliver_skills(task, worktree, secrets).await;
        let mut failure: Option<String> = None;
        let mut failed_check = String::new();
        let mut mailbox = Mailbox::new(
            keeper.signals.clone(),
            HeldLease {
                task_id: task.id,
                lease_epoch: task.epoch,
            },
        );
        let live = self.shared.live_of(&self.credentials.name);
        let delivered = |message: &PendingMessage| {
            self.emit(SessionEvent::Message {
                body: message.body.clone(),
            });
            if let Some(live) = &live {
                live.delivered(message.id);
            }
        };
        let asking = |wait| self.emit(SessionEvent::Asking { wait });
        let reply_wait = config.lease.effective_reply_wait();
        let (mut round, mut replies) = (0, 0);
        // The loop this attempt runs: today the standard one, the harness and
        // the checks with `fix_rounds` returns to the harness.
        let mut def = self.resolve_loop(task, config.prompt.fix_rounds, !checks.is_empty());
        let mut applied = 0;
        let mut harness_at = def
            .modules
            .iter()
            .position(|module| module.kind == loop_def::ModuleKind::Harness)
            .unwrap_or(0);
        let mut checks_at = def
            .modules
            .iter()
            .position(|module| module.kind == loop_def::ModuleKind::Checks)
            .unwrap_or(1);
        if let (Some(live), Some(pin)) = (&live, &task.attempt_loop) {
            live.line(
                OutputSource::Runner,
                &LoopEvent::LoopSelected {
                    name: pin.name.clone(),
                    revision: pin.revision,
                    reasons: pin.reasons.clone(),
                }
                .to_line(),
            );
        }
        let mut state = loop_def::State::default();
        loop {
            let failures: u32 = state.returns.iter().sum();
            match self
                .boundary(keeper, task, &mut def, harness_at, &mut applied, failures)
                .await
            {
                Ok(()) => {}
                Err(finish) => return finish,
            }
            harness_at = Self::module_at(&def, loop_def::ModuleKind::Harness, harness_at);
            checks_at = Self::module_at(&def, loop_def::ModuleKind::Checks, checks_at);
            state.position = harness_at;
            let values =
                prompt::values(&task.detail, &task.branch, checks, None, failure.as_deref());
            let rendered = match prompt::render(&checkout.template, &values) {
                Ok(rendered) => rendered,
                Err(error) => return Finish::release(error.to_string()),
            };
            let failure_block = values.get("check_failure").map_or("", String::as_str);
            let text = crate::instructions::prepend(
                &preamble,
                prompt::with_failure(rendered, &checkout.template, failure_block),
            );
            let text = with_questions(text, reply_wait);
            let mail = mailbox.take();
            let text = with_messages(text, &mail);
            let prompt_file = task.run_dir.join("prompt.md");
            if let Err(error) = tokio::fs::write(&prompt_file, &text).await {
                return Finish::release(format!("cannot write the prompt: {error}"));
            }
            let mut spec = harness::spec(
                &self.harness,
                &Launch {
                    prompt: &text,
                    prompt_file: &prompt_file,
                    model: self.credentials.model.as_deref(),
                    worktree: &worktree.path,
                    task_id: &task_id,
                    branch: &task.branch,
                    checks,
                    read_only: false,
                    sandboxed: container.is_some(),
                    secrets,
                    log: task.run_dir.join("harness.log"),
                },
            );
            // What the harness profile sets stands.
            for (variable, value) in checkout.identity.variables() {
                if !spec.env.iter().any(|(name, _)| name == variable) {
                    spec.env.push((variable.to_owned(), value.to_owned()));
                }
            }
            spec.live = self
                .shared
                .live_of(&self.credentials.name)
                .map(|live| (live, OutputSource::Harness));
            let spec = match container {
                Some(container) => container.wrap(spec),
                None => spec,
            };
            if let Some(live) = &live {
                live.line(
                    OutputSource::Runner,
                    &LoopEvent::ModuleStarted {
                        module: def.modules[harness_at].id.clone(),
                        round: round + 1,
                    }
                    .to_line(),
                );
            }
            self.emit(SessionEvent::HarnessStarted { round });
            let started = Instant::now();
            let started_at = task.started(AttemptPhase::Harness);
            let log_start = tokio::fs::metadata(task.run_dir.join("harness.log"))
                .await
                .map_or(0, |metadata| metadata.len());
            let metering = Metering::start(
                &task.reporter,
                task.id,
                task.epoch,
                task.run_dir.join("harness.log"),
                log_start,
            );
            let mut process = match Process::spawn(&spec).await {
                Ok(process) => process,
                Err(error) => {
                    return Finish::Release {
                        reason: error.to_string(),
                        fast_crash: true,
                    };
                }
            };
            mail.iter().for_each(delivered);
            round += 1;
            let output = process.lines();
            let watch = Watch {
                worktree: Some(worktree),
                output: Some(output),
                busy: false,
            };
            let conversation = process.take_input();
            let streams = conversation.is_some();
            let waiting = async {
                match conversation {
                    Some((input, turns)) => tokio::select! {
                        status = process.wait() => status,
                        () = mailbox.converse(input, turns, reply_wait, asking, delivered) => {
                            unreachable!()
                        }
                    },
                    None => process.wait().await,
                }
            };
            let waited = keeper.guard(waiting, watch).await;
            if waited.is_err() {
                process.terminate(GRACE).await;
            }
            let succeeded = matches!(&waited, Ok(Ok(status)) if status.success());
            task.phase(AttemptPhase::Harness, started_at, succeeded);
            metering.finish().await;
            let status = match waited {
                Err(interrupt) => return Finish::from(interrupt),
                Ok(Err(error)) => return Finish::release(format!("lost the harness: {error}")),
                Ok(Ok(status)) => status,
            };
            self.emit(SessionEvent::HarnessExited {
                code: status.code(),
            });
            if let Some(live) = &live {
                live.line(
                    OutputSource::Runner,
                    &LoopEvent::ModuleEnded {
                        module: def.modules[harness_at].id.clone(),
                        ok: status.success(),
                    }
                    .to_line(),
                );
            }
            if !status.success() {
                let how = status.code().map_or_else(
                    || "on a signal".to_owned(),
                    |code| format!("with code {code}"),
                );
                return Finish::Release {
                    reason: format!("the harness exited {how}"),
                    fast_crash: started.elapsed() < FAST_CRASH,
                };
            }
            // A harness that reads no messages while it works asks its
            // question as it exits: the reply, if one comes, starts a round.
            if !streams
                && !reply_wait.is_zero()
                && !mailbox.has_mail()
                && replies < MAX_REPLY_ROUNDS
                && tail_asks_for_reply(&process.tail())
            {
                asking(reply_wait);
                match keeper
                    .guard(mailbox.wait_for_mail(reply_wait), Watch::busy())
                    .await
                {
                    Err(interrupt) => return Finish::from(interrupt),
                    Ok(true) => {
                        replies += 1;
                        continue;
                    }
                    Ok(false) => {}
                }
            }
            // A message the harness did not read gets a round of its own.
            let reply = mailbox.has_mail() && replies < MAX_REPLY_ROUNDS;
            if checks.is_empty() {
                if reply {
                    replies += 1;
                    continue;
                }
                return Finish::Propose;
            }
            match self
                .boundary(keeper, task, &mut def, checks_at, &mut applied, failures)
                .await
            {
                Ok(()) => {}
                Err(finish) => return finish,
            }
            state.position = checks_at;
            if let Some(live) = &live {
                live.line(
                    OutputSource::Runner,
                    &LoopEvent::ModuleStarted {
                        module: def.modules[checks_at].id.clone(),
                        round,
                    }
                    .to_line(),
                );
            }
            let log = task.run_dir.join("checks.log");
            let gate = &self.shared.checks_gate;
            let mut checks_started = None;
            let checked = keeper
                .guard(
                    async {
                        let _permit = gate.acquire().await;
                        checks_started = Some(task.started(AttemptPhase::Checks));
                        let live = live.as_ref();
                        run_checks(checks, &worktree.path, &log, secrets, container, live).await
                    },
                    Watch::busy(),
                )
                .await;
            let outcomes = match checked {
                Err(interrupt) => return Finish::from(interrupt),
                Ok(outcomes) => outcomes,
            };
            if let Some(started_at) = checks_started {
                // They ran one after the other, each for its duration.
                let mut at = started_at;
                for outcome in &outcomes {
                    let ended_at =
                        at + chrono::Duration::from_std(outcome.duration).unwrap_or_default();
                    task.reporter.check(
                        task.id,
                        task.epoch,
                        &outcome.name,
                        at,
                        ended_at,
                        outcome.passed,
                    );
                    at = ended_at;
                }
                let passed = outcomes.iter().all(|outcome| outcome.passed);
                task.phase(AttemptPhase::Checks, started_at, passed);
                if let Some(live) = &live {
                    for outcome in &outcomes {
                        live.line(
                            OutputSource::Runner,
                            &LoopEvent::CheckResult {
                                name: outcome.name.clone(),
                                passed: outcome.passed,
                            }
                            .to_line(),
                        );
                    }
                    live.line(
                        OutputSource::Runner,
                        &LoopEvent::ModuleEnded {
                            module: def.modules[checks_at].id.clone(),
                            ok: passed,
                        }
                        .to_line(),
                    );
                }
            }
            let Some(failed) = outcomes.iter().find(|outcome| !outcome.passed) else {
                self.emit(SessionEvent::ChecksPassed {
                    count: outcomes.len(),
                });
                if mailbox.has_mail() && replies < MAX_REPLY_ROUNDS {
                    replies += 1;
                    failure = None;
                    continue;
                }
                return Finish::Propose;
            };
            self.emit(SessionEvent::CheckFailed {
                name: failed.name.clone(),
            });
            failed_check.clone_from(&failed.name);
            failure = Some(format!("$ {}\n{}", failed.name, failed.tail));
            // The loop decides whether another round may fix it.
            match loop_def::next(&def, &mut state, loop_def::Event::Failed) {
                loop_def::Outcome::Run(_) | loop_def::Outcome::AwaitApproval(_) => {}
                loop_def::Outcome::Finish | loop_def::Outcome::Stop => break,
            }
        }
        Finish::release(format!("the check {failed_check} still fails"))
    }

    /// The position of the first module of `kind` in `def`, or `fallback`.
    fn module_at(def: &loop_def::Loop, kind: loop_def::ModuleKind, fallback: usize) -> usize {
        def.modules
            .iter()
            .position(|module| module.kind == kind)
            .unwrap_or(fallback)
    }

    /// What people decided about this attempt, as the latest signals say.
    fn control_of(keeper: &Keeper, task: &Task) -> Option<AttemptControl> {
        keeper
            .signals
            .borrow()
            .controls
            .iter()
            .find(|control| control.task_id == task.id && control.lease_epoch == task.epoch)
            .cloned()
    }

    /// Stops at the boundary before the module at `position` while the attempt
    /// is paused or the module's gate is closed, and takes in an edited loop
    /// (at most once per edit, counted by `applied`). The lease keeps renewing
    /// while it waits; after `MAX_PAUSE` the task is released.
    async fn boundary(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        def: &mut loop_def::Loop,
        position: usize,
        applied: &mut i64,
        failures: u32,
    ) -> Result<(), Finish> {
        let waiting_since = Instant::now();
        let mut signals = keeper.signals.clone();
        let live = self.shared.live_of(&self.credentials.name);
        let report = |event: &LoopEvent| {
            if let Some(live) = &live {
                live.line(OutputSource::Runner, &event.to_line());
            }
        };
        let mut told = false;
        loop {
            let control = Self::control_of(keeper, task);
            if let Some(control) = &control
                && control.revision > *applied
            {
                *applied = control.revision;
                // The server validated it; an unreadable one changes nothing.
                if let Some(edited) = control
                    .edited_loop
                    .as_ref()
                    .and_then(loop_def::Loop::from_document)
                {
                    *def = edited;
                    report(&LoopEvent::LoopChanged {
                        revision: control.revision,
                    });
                }
            }
            let module = def.modules.get(position);
            let id = module.map(|module| module.id.as_str());
            if let (Some(control), Some(id)) = (&control, id)
                && control.rejected.iter().any(|name| name == id)
            {
                return Err(Finish::release(format!(
                    "the gate before `{id}` was refused"
                )));
            }
            let gated = module.is_some_and(|module| {
                module.gate == loop_def::Gate::Approval || def.adapted_gate(&module.id, failures)
            }) && !control.as_ref().is_some_and(|control| {
                id.is_some_and(|id| control.approved.iter().any(|name| name == id))
            });
            let paused = control.as_ref().is_some_and(|control| control.paused);
            let module_id = id.unwrap_or_default().to_owned();
            if !paused && !gated {
                if told {
                    report(&LoopEvent::Resumed { module: module_id });
                }
                return Ok(());
            }
            if !told {
                told = true;
                report(&LoopEvent::Waiting {
                    module: module_id,
                    reason: if paused { "paused" } else { "gate" }.to_owned(),
                });
            }
            if waiting_since.elapsed() >= MAX_PAUSE {
                return Err(Finish::release(
                    "the attempt waited too long to be resumed or approved".to_owned(),
                ));
            }
            let wait = async {
                let _ = tokio::time::timeout(CONTROL_POLL, signals.changed()).await;
            };
            if let Err(interrupt) = keeper.guard(wait, Watch::busy()).await {
                return Err(Finish::from(interrupt));
            }
        }
    }

    /// The loop this attempt runs. The built-in `standard` loop takes its
    /// rounds from the repository's `.magentos.toml`, so no configuration
    /// breaks; a loop a person wrote is used as it was pinned. A loop that
    /// does not read, or is not meant for the harness and checks, falls back
    /// to the standard one.
    fn resolve_loop(&self, task: &Task, fix_rounds: u32, with_checks: bool) -> loop_def::Loop {
        let standard = || loop_def::Loop::standard(fix_rounds, with_checks);
        let Some(pin) = &task.attempt_loop else {
            return standard();
        };
        if pin.revision == 0 {
            return standard();
        }
        loop_def::Loop::from_document(&pin.document)
            .filter(|def| {
                def.modules
                    .iter()
                    .any(|module| module.kind == loop_def::ModuleKind::Harness)
            })
            .unwrap_or_else(standard)
    }

    /// Tests or reviews the change the task is about, then reports.
    async fn verify(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: &Checkout,
        secrets: &TaskEnvironment,
        container: Option<&Container>,
        change: &VerifiedChange,
    ) -> Finish {
        match task.detail.task.kind {
            TaskKind::Test => {
                self.test_change(keeper, task, checkout, secrets, container, change)
                    .await
            }
            _ => {
                self.review_change(keeper, task, checkout, container, change)
                    .await
            }
        }
    }

    /// Runs every check of the repository on the change's commit, reporting
    /// each as it ends, whether or not an earlier one failed.
    async fn test_change(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: &Checkout,
        secrets: &TaskEnvironment,
        container: Option<&Container>,
        change: &VerifiedChange,
    ) -> Finish {
        let worktree = &checkout.worktree;
        let mut checks = checkout.config.checks.clone();
        if checks.is_empty() {
            checks = verification::preset_checks(&checkout.files_dir);
        }
        let sequence = std::sync::atomic::AtomicU32::new(0);
        let isolated = container.is_some();
        if checks.is_empty() {
            let failed = [checks::CheckOutcome {
                name: "checks".to_owned(),
                passed: false,
                duration: Duration::ZERO,
                tail: format!(
                    "the repository's {CONFIG_FILE} names no checks and its stack is not known"
                ),
            }];
            return match self
                .report_test(task, change, isolated, &failed, &[], true, &sequence)
                .await
            {
                Ok(()) => Finish::Reported,
                Err(reason) => Finish::release(reason),
            };
        }
        let names: Vec<String> = checks.iter().map(|check| check.name.clone()).collect();
        let live = self.shared.live_of(&self.credentials.name);
        let log = task.run_dir.join("checks.log");
        let gate = &self.shared.checks_gate;
        let mut outcomes = Vec::new();
        for (index, check) in checks.iter().enumerate() {
            let pending: Vec<&str> = names[index..].iter().map(String::as_str).collect();
            // Progress is for people watching; a lost report changes nothing.
            let _ = self
                .report_test(
                    task, change, isolated, &outcomes, &pending, false, &sequence,
                )
                .await;
            let started_at = task.started(AttemptPhase::Checks);
            let ran = keeper
                .guard(
                    async {
                        let _permit = gate.acquire().await;
                        run_checks(
                            std::slice::from_ref(check),
                            &worktree.path,
                            &log,
                            secrets,
                            container,
                            live.as_ref(),
                        )
                        .await
                    },
                    Watch::busy(),
                )
                .await;
            match ran {
                Err(interrupt) => return Finish::from(interrupt),
                Ok(mut ran) => {
                    let passed = ran.iter().all(|outcome| outcome.passed);
                    task.phase(AttemptPhase::Checks, started_at, passed);
                    outcomes.append(&mut ran);
                }
            }
        }
        match self
            .report_test(task, change, isolated, &outcomes, &[], true, &sequence)
            .await
        {
            Ok(()) => Finish::Reported,
            Err(reason) => Finish::release(reason),
        }
    }

    /// Sends a test's checks so far, or all of them with `done`.
    #[expect(
        clippy::too_many_arguments,
        reason = "one report, built from the test's state"
    )]
    async fn report_test(
        &self,
        task: &Task,
        change: &VerifiedChange,
        container: bool,
        outcomes: &[checks::CheckOutcome],
        pending: &[&str],
        done: bool,
        sequence: &std::sync::atomic::AtomicU32,
    ) -> Result<(), String> {
        let request = SubmitVerificationRequest {
            lease_epoch: task.epoch,
            submission: VerificationSubmission::Test {
                commit_sha: change.commit_sha.clone(),
                container,
                checks: verification::report(outcomes, pending),
                image_digest: None,
                done,
            },
        };
        self.submit(task, request, sequence).await
    }

    /// Asks the harness to review the change read-only, and reports its verdict.
    async fn review_change(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: &Checkout,
        container: Option<&Container>,
        change: &VerifiedChange,
    ) -> Finish {
        // Fail closed, as a discussion does: a reviewer must not write.
        if self.harness.read_only_args.is_empty() {
            return Finish::Release {
                reason: "the harness has no `read_only_args`, so it cannot review read-only; \
                         set them in its `[harness.<name>]`"
                    .to_owned(),
                fast_crash: true,
            };
        }
        static NO_SECRETS: TaskEnvironment = TaskEnvironment::NONE;
        let secrets = &NO_SECRETS;
        let worktree = &checkout.worktree;
        let task_id = task.id.0.to_string();
        let text = verification::review_prompt(
            &task.detail.task.title,
            task.detail.task.description.trim(),
            &task.base_sha,
            &change.commit_sha,
        );
        let prompt_file = task.run_dir.join("prompt.md");
        if let Err(error) = tokio::fs::write(&prompt_file, &text).await {
            return Finish::release(format!("cannot write the prompt: {error}"));
        }
        let live = self.shared.live_of(&self.credentials.name);
        let mut spec = harness::spec(
            &self.harness,
            &Launch {
                prompt: &text,
                prompt_file: &prompt_file,
                model: self.credentials.model.as_deref(),
                worktree: &worktree.path,
                task_id: &task_id,
                branch: &task.branch,
                checks: &[],
                read_only: true,
                sandboxed: container.is_some(),
                secrets,
                log: task.run_dir.join("harness.log"),
            },
        );
        for (variable, value) in checkout.identity.variables() {
            if !spec.env.iter().any(|(name, _)| name == variable) {
                spec.env.push((variable.to_owned(), value.to_owned()));
            }
        }
        spec.live = live.map(|live| (live, OutputSource::Harness));
        let spec = match container {
            Some(container) => container.wrap(spec),
            None => spec,
        };
        let started = Instant::now();
        let started_at = task.started(AttemptPhase::Harness);
        let mut process = match Process::spawn(&spec).await {
            Ok(process) => process,
            Err(error) => {
                return Finish::Release {
                    reason: error.to_string(),
                    fast_crash: true,
                };
            }
        };
        // A `stream-json` harness waits for more input after its answer: one
        // review is one turn, so the input closes when the turn ends.
        let conversation = process.take_input();
        let waiting = async {
            match conversation {
                Some((input, mut turns)) => {
                    let ended = async {
                        loop {
                            if turns.borrow().ended >= 1 {
                                break;
                            }
                            if turns.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    };
                    tokio::select! {
                        status = process.wait() => status,
                        () = ended => {
                            drop(input);
                            process.wait().await
                        }
                    }
                }
                None => process.wait().await,
            }
        };
        let waited = keeper.guard(waiting, Watch::busy()).await;
        if waited.is_err() {
            process.terminate(GRACE).await;
        }
        let succeeded = matches!(&waited, Ok(Ok(status)) if status.success());
        task.phase(AttemptPhase::Harness, started_at, succeeded);
        let status = match waited {
            Err(interrupt) => return Finish::from(interrupt),
            Ok(Err(error)) => return Finish::release(format!("lost the harness: {error}")),
            Ok(Ok(status)) => status,
        };
        if !status.success() {
            return Finish::Release {
                reason: "the reviewer's harness failed".to_owned(),
                fast_crash: started.elapsed() < FAST_CRASH,
            };
        }
        let output = tokio::fs::read(task.run_dir.join("harness.log"))
            .await
            .map(|log| String::from_utf8_lossy(&log).into_owned())
            .unwrap_or_default();
        let verdict = verification::verdict_in_output(&output)
            .or_else(|| verification::verdict_in(&process.tail()));
        let (approved, findings) = match verdict {
            Some(Ok(verdict)) => verdict,
            Some(Err(problem)) => {
                return Finish::release(format!("the reviewer's verdict is not valid: {problem}"));
            }
            None => return Finish::release("the reviewer gave no verdict".to_owned()),
        };
        let request = SubmitVerificationRequest {
            lease_epoch: task.epoch,
            submission: VerificationSubmission::Review {
                commit_sha: change.commit_sha.clone(),
                approved,
                findings,
            },
        };
        match self
            .submit(task, request, &std::sync::atomic::AtomicU32::new(0))
            .await
        {
            Ok(()) => Finish::Reported,
            Err(reason) => Finish::release(reason),
        }
    }

    /// Sends a verification report, trying again while the answer is unknown.
    async fn submit(
        &self,
        task: &Task,
        request: SubmitVerificationRequest,
        sequence: &std::sync::atomic::AtomicU32,
    ) -> Result<(), String> {
        let count = sequence.fetch_add(1, Ordering::Relaxed);
        let key = derived_key(
            "runner-verify",
            &[
                &task.id.0.to_string(),
                &task.epoch.to_string(),
                &count.to_string(),
            ],
        );
        let mut last = String::new();
        for attempt in 0..3_u64 {
            match self.api.submit_verification(task.id, &request, &key).await {
                Ok(_) => return Ok(()),
                Err(error) => {
                    last = error.to_string();
                    sleep(Duration::from_millis(500 * (attempt + 1))).await;
                }
            }
        }
        Err(format!("cannot report the verification: {last}"))
    }

    /// Talks with the person who opened a discussion: the harness answers
    /// each message, read-only, and each ticket it proposes goes to Magentos.
    /// The discussion ends when the person stops answering: the release
    /// closes it, and nothing it changed is pushed.
    async fn discuss(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: &Checkout,
        container: Option<&Container>,
    ) -> Finish {
        // Fail closed: a harness with no way to cut its tools to reading would
        // leave the prompt as the only rule, and a discussion must not write.
        if self.harness.read_only_args.is_empty() {
            return Finish::Release {
                reason: "the harness has no `read_only_args`, so it cannot hold a discussion \
                         read-only; set them in its `[harness.<name>]`"
                    .to_owned(),
                fast_crash: true,
            };
        }
        // A discussion only reads and talks: it gets none of the task's secrets.
        static NO_SECRETS: TaskEnvironment = TaskEnvironment::NONE;
        let secrets = &NO_SECRETS;
        let worktree = &checkout.worktree;
        let task_id = task.id.0.to_string();
        let mut mailbox = Mailbox::new(
            keeper.signals.clone(),
            HeldLease {
                task_id: task.id,
                lease_epoch: task.epoch,
            },
        )
        .always_waiting();
        let live = self.shared.live_of(&self.credentials.name);
        let transcript = std::sync::Mutex::new(Vec::<Said>::new());
        let said_so_far = || {
            transcript
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let proposed = std::sync::atomic::AtomicU32::new(0);
        // Set once a split the model proposed was made, which ends a plan task.
        let split_done = std::sync::atomic::AtomicBool::new(false);
        let split_signal = tokio::sync::Notify::new();
        let delivered = |message: &PendingMessage| {
            said_so_far().push(Said::Person(message.body.clone()));
            self.emit(SessionEvent::Message {
                body: message.body.clone(),
            });
            if let Some(live) = &live {
                live.delivered(message.id);
            }
        };
        let asking = |wait| self.emit(SessionEvent::Asking { wait });
        let reply_wait = checkout
            .config
            .lease
            .effective_reply_wait()
            .max(DISCUSSION_REPLY_WAIT);
        let minutes = reply_wait.as_secs().div_ceil(60);
        for round in 0..MAX_DISCUSSION_ROUNDS {
            let mail = mailbox.take();
            let mut said = said_so_far().clone();
            said.extend(
                mail.iter()
                    .map(|message| Said::Person(message.body.clone())),
            );
            let text = if task.detail.task.kind == TaskKind::Discussion {
                discussion::prompt(&task.detail, &said)
            } else {
                planning::prompt(&task.detail)
            };
            let prompt_file = task.run_dir.join("prompt.md");
            if let Err(error) = tokio::fs::write(&prompt_file, &text).await {
                return Finish::release(format!("cannot write the prompt: {error}"));
            }
            // No check may run: the model gets no command beyond reading.
            let mut spec = harness::spec(
                &self.harness,
                &Launch {
                    prompt: &text,
                    prompt_file: &prompt_file,
                    model: self.credentials.model.as_deref(),
                    worktree: &worktree.path,
                    task_id: &task_id,
                    branch: &task.branch,
                    checks: &[],
                    read_only: true,
                    sandboxed: container.is_some(),
                    secrets,
                    log: task.run_dir.join("harness.log"),
                },
            );
            for (variable, value) in checkout.identity.variables() {
                if !spec.env.iter().any(|(name, _)| name == variable) {
                    spec.env.push((variable.to_owned(), value.to_owned()));
                }
            }
            spec.live = live.clone().map(|live| (live, OutputSource::Harness));
            let spec = match container {
                Some(container) => container.wrap(spec),
                None => spec,
            };
            self.emit(SessionEvent::HarnessStarted { round });
            let started = Instant::now();
            let started_at = task.started(AttemptPhase::Harness);
            let log_start = tokio::fs::metadata(task.run_dir.join("harness.log"))
                .await
                .map_or(0, |metadata| metadata.len());
            let metering = Metering::start(
                &task.reporter,
                task.id,
                task.epoch,
                task.run_dir.join("harness.log"),
                log_start,
            );
            let mut process = match Process::spawn(&spec).await {
                Ok(process) => process,
                Err(error) => {
                    return Finish::Release {
                        reason: error.to_string(),
                        fast_crash: true,
                    };
                }
            };
            mail.iter().for_each(delivered);
            let conversation = process.take_input();
            let streams = conversation.is_some();
            let waiting = async {
                match conversation {
                    Some((input, turns)) => {
                        let mut replies = turns.clone();
                        let answering = async {
                            while replies.changed().await.is_ok() {
                                let reply = replies.borrow_and_update().reply.clone();
                                said_so_far().push(Said::Agent(reply.clone()));
                                if let Some(ticket) = discussion::ticket_in(&reply) {
                                    self.propose_ticket(task, ticket, &proposed).await;
                                }
                                if let Some(split) = planning::split_in(&reply)
                                    && self.apply_split(task, split).await
                                {
                                    split_done.store(true, Ordering::Relaxed);
                                    split_signal.notify_one();
                                }
                            }
                            std::future::pending::<()>().await;
                        };
                        tokio::select! {
                            status = process.wait() => status,
                            () = mailbox.converse(input, turns, reply_wait, asking, delivered) => {
                                unreachable!()
                            }
                            () = answering => unreachable!(),
                            () = split_signal.notified() => {
                                process.terminate(GRACE).await;
                                process.wait().await
                            }
                        }
                    }
                    None => process.wait().await,
                }
            };
            // A discussion waits on a person: its silences are not idleness.
            let waited = keeper.guard(waiting, Watch::busy()).await;
            if waited.is_err() {
                process.terminate(GRACE).await;
            }
            let succeeded = matches!(&waited, Ok(Ok(status)) if status.success());
            task.phase(AttemptPhase::Harness, started_at, succeeded);
            metering.finish().await;
            if split_done.load(Ordering::Relaxed) {
                // The server ended the plan task with the split.
                return Finish::Reported;
            }
            let status = match waited {
                Err(interrupt) => return Finish::from(interrupt),
                Ok(Err(error)) => return Finish::release(format!("lost the harness: {error}")),
                Ok(Ok(status)) => status,
            };
            self.emit(SessionEvent::HarnessExited {
                code: status.code(),
            });
            if !status.success() {
                let how = status.code().map_or_else(
                    || "on a signal".to_owned(),
                    |code| format!("with code {code}"),
                );
                return Finish::Release {
                    reason: format!("the harness exited {how}"),
                    fast_crash: started.elapsed() < FAST_CRASH,
                };
            }
            if !streams {
                // A harness that starts afresh each round said its reply as it
                // exited: in its log since the round began.
                let output = tokio::fs::read(task.run_dir.join("harness.log"))
                    .await
                    .map(|log| {
                        let start = usize::try_from(log_start)
                            .unwrap_or(usize::MAX)
                            .min(log.len());
                        String::from_utf8_lossy(&log[start..]).into_owned()
                    })
                    .unwrap_or_default();
                let tail = process.tail();
                said_so_far().push(Said::Agent(tail.clone()));
                if let Some(ticket) = discussion::ticket_in_output(&output) {
                    self.propose_ticket(task, ticket, &proposed).await;
                }
                if let Some(split) = planning::split_in_output(&output)
                    && self.apply_split(task, split).await
                {
                    return Finish::Reported;
                }
                if !mailbox.has_mail() {
                    asking(reply_wait);
                    match keeper
                        .guard(mailbox.wait_for_mail(reply_wait), Watch::busy())
                        .await
                    {
                        Err(interrupt) => return Finish::from(interrupt),
                        Ok(true) => {}
                        Ok(false) => break,
                    }
                }
            } else if !mailbox.has_mail() {
                // The harness ended after its last turn went unanswered.
                break;
            }
        }
        Finish::release(format!(
            "the discussion ended: no reply in {minutes} minutes"
        ))
    }

    /// Splits the task a plan task is for into the subtasks its model wrote,
    /// with the lease of the plan task. Says why, and returns `false`, when
    /// the server refuses: the model may answer again.
    async fn apply_split(
        &self,
        task: &Task,
        split: Result<Vec<magentos_contracts::SubtaskSpec>, String>,
    ) -> bool {
        let subtasks = match split {
            Ok(subtasks) => subtasks,
            Err(problem) => {
                self.emit(SessionEvent::Warning {
                    message: format!("the model proposed a split that is not valid: {problem}"),
                });
                return false;
            }
        };
        // A plan task splits the task it was made for.
        let target = task.detail.task.parent_task_id.unwrap_or(task.id);
        let request = magentos_contracts::SplitTaskRequest {
            subtasks,
            reason: Some(format!("planned by task {}", task.id.0)),
            dry_run: false,
            planning_task_id: Some(task.id),
            lease_epoch: Some(task.epoch),
        };
        let key = derived_key(
            "runner-split",
            &[&task.id.0.to_string(), &task.epoch.to_string()],
        );
        let api = self.api.clone();
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        match retry(Some(deadline), || api.split_task(target, &request, &key)).await {
            Ok(response) => {
                self.emit(SessionEvent::Warning {
                    message: if response.proposal_id.is_some() {
                        "proposed a split; a person decides whether it is made".to_owned()
                    } else {
                        format!("split into {} subtasks", response.children.len())
                    },
                });
                true
            }
            Err(error) => {
                self.emit(SessionEvent::Warning {
                    message: format!("could not split the task: {error}"),
                });
                false
            }
        }
    }

    /// Whether the work is too big or spread too wide to be one change, by the
    /// limits of its repository: when it is, and the server agrees by making a
    /// plan task for a planner, the reason to release the task with. `None`
    /// lets the work go on.
    async fn needs_split(&self, task: &Task, checkout: &Checkout) -> Option<String> {
        let limits = self
            .api
            .effective_limits(task.detail.repository.id)
            .await
            .ok()?;
        let detection = limits.limits.get("detection")?;
        if !detection
            .get("enabled")
            .and_then(serde_json::Value::as_bool)?
        {
            return None;
        }
        let at_most = |name: &str| -> Option<u32> {
            detection
                .get(name)?
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
        };
        let stats = checkout.worktree.diff_stats(&task.base_sha).await.ok()?;
        if stats.files <= at_most("max_files")?
            && stats.lines <= at_most("max_lines")?
            && stats.top_level_dirs <= at_most("max_top_level_dirs")?
        {
            return None;
        }
        let reason = format!(
            "the change touches {} files and {} lines across {} top-level directories",
            stats.files, stats.lines, stats.top_level_dirs
        );
        let request = magentos_contracts::NeedsSplitRequest {
            lease_epoch: task.epoch,
            reason: reason.clone(),
            files: stats.files,
            lines: stats.lines,
            top_level_dirs: stats.top_level_dirs,
        };
        let key = derived_key(
            "runner-needs-split",
            &[&task.id.0.to_string(), &task.epoch.to_string()],
        );
        let response = self.api.needs_split(task.id, &request, &key).await.ok()?;
        response.plan_task.map(|plan| {
            format!(
                "needs_split: {reason}; a planner was asked to split it (task {})",
                plan.id.0
            )
        })
    }

    /// Proposes the ticket a discussion's model wrote, or says why it cannot.
    async fn propose_ticket(
        &self,
        task: &Task,
        ticket: Result<magentos_contracts::TicketSpec, String>,
        proposed: &std::sync::atomic::AtomicU32,
    ) {
        let spec = match ticket {
            Ok(spec) => spec,
            Err(problem) => {
                self.emit(SessionEvent::Warning {
                    message: format!("the model proposed a ticket that is not valid: {problem}"),
                });
                return;
            }
        };
        let count = proposed.fetch_add(1, Ordering::Relaxed);
        let key = derived_key(
            "runner-ticket",
            &[
                &task.id.0.to_string(),
                &task.epoch.to_string(),
                &count.to_string(),
            ],
        );
        let request = ProposeTicketRequest {
            lease_epoch: task.epoch,
            spec,
        };
        let api = self.api.clone();
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        match retry(Some(deadline), || {
            api.propose_ticket(task.id, &request, &key)
        })
        .await
        {
            Ok(proposal) => self.emit(SessionEvent::TicketProposed {
                title: proposal.spec.title,
            }),
            Err(error) => self.emit(SessionEvent::Warning {
                message: format!("could not propose the ticket: {error}"),
            }),
        }
    }

    /// Ends the task as `finish` says, then cleans up.
    async fn finish(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: Option<&Checkout>,
        finish: Finish,
    ) {
        let mut pushed = None;
        let ending = match (finish, checkout) {
            (Finish::Reported, _) => Ending::Proposed,
            (Finish::Propose, Some(checkout))
                if !task.discussion() && task.verifies().is_none() =>
            {
                if let Some(reason) = self.needs_split(task, checkout).await {
                    // Keep the work on the task's branch for the planner and
                    // the next attempt to read, then hand the task back.
                    pushed = self.push_work(task, checkout).await;
                    self.release(keeper, task, reason).await
                } else {
                    self.publish(keeper, task, checkout, &mut pushed).await
                }
            }
            (finish, checkout) => {
                // A discussion is read-only: what it left is not kept.
                if let Some(checkout) =
                    checkout.filter(|_| !task.discussion() && task.verifies().is_none())
                {
                    pushed = self.push_work(task, checkout).await;
                }
                match finish {
                    Finish::Lost => self.lost(task),
                    Finish::Release { reason, .. } => self.release(keeper, task, reason).await,
                    Finish::Abort | Finish::Propose | Finish::Reported => {
                        self.release(keeper, task, "the runner was stopped".to_owned())
                            .await
                    }
                }
            }
        };
        self.cleanup(task, checkout, ending, pushed).await;
    }

    /// Commits what is left, pushes, and proposes the change.
    async fn publish(
        &self,
        keeper: &mut Keeper,
        task: &Task,
        checkout: &Checkout,
        pushed: &mut Option<String>,
    ) -> Ending {
        let worktree = &checkout.worktree;
        let commit_leftovers = self.shared.config.runner.commit_leftovers;
        let commit_hooks = self.shared.config.runner.commit_hooks;
        let message = format!(
            "{}\n\nCommitted by magentos run for task {}.",
            task.detail.task.title, task.id.0
        );
        keeper.listening = false;
        let credential = self.git_credential(task.detail.repository.id);
        // The push phase starts once there is a commit to push: a session that
        // left nothing never shows one.
        let mut pushing_at = None;
        let pushing = keeper
            .guard(
                async {
                    if commit_leftovers && worktree.is_dirty().await? {
                        let identity = &checkout.identity;
                        worktree
                            .commit_all(&message, commit_hooks, identity)
                            .await?;
                    }
                    if worktree.commits_since(&task.base_sha).await? == 0 {
                        return Ok(None);
                    }
                    pushing_at = Some(task.started(AttemptPhase::Push));
                    self.refuse_leaks(task, worktree).await?;
                    checkout
                        .repo
                        .push(worktree, &task.base_sha, &credential)
                        .await
                        .map(Some)
                },
                Watch::busy(),
            )
            .await;
        match (&pushing, pushing_at) {
            (Ok(Ok(Some(_))), Some(at)) => task.phase(AttemptPhase::Push, at, true),
            (Ok(Err(_)), Some(at)) => task.phase(AttemptPhase::Push, at, false),
            _ => {}
        }
        let sha = match pushing {
            Err(interrupt) => return self.interrupted(keeper, task, interrupt).await,
            Ok(Err(error)) => {
                return self
                    .release(keeper, task, format!("cannot push: {error}"))
                    .await;
            }
            Ok(Ok(None)) => {
                return self
                    .release(keeper, task, "the harness committed nothing".to_owned())
                    .await;
            }
            Ok(Ok(Some(sha))) => sha,
        };
        *pushed = Some(sha.clone());
        self.emit(SessionEvent::Pushed {
            branch: task.branch.clone(),
            sha: sha.clone(),
        });

        let key = derived_key(
            "runner-propose",
            &[&task.id.0.to_string(), &task.epoch.to_string(), &sha],
        );
        let request = ProposeChangeRequest {
            lease_epoch: task.epoch,
            result_sha: sha.clone(),
            branch: task.branch.clone(),
        };
        let api = self.api.clone();
        let proposed = keeper
            .guard(
                retry(None, || api.propose_change(task.id, &request, &key)),
                Watch::busy(),
            )
            .await;
        match proposed {
            Err(interrupt) => self.interrupted(keeper, task, interrupt).await,
            Ok(Ok(change)) => {
                self.emit(SessionEvent::Proposed {
                    change_id: change.id,
                });
                Ending::Proposed
            }
            // Never retried under a new key: the change may exist already.
            Ok(Err(error)) if error.retryable => {
                let found = api.list_changes(task.id).await.ok().and_then(|list| {
                    list.changes
                        .into_iter()
                        .find(|change| change.lease_epoch == task.epoch && change.result_sha == sha)
                });
                if let Some(change) = found {
                    self.emit(SessionEvent::Proposed {
                        change_id: change.id,
                    });
                    Ending::Proposed
                } else {
                    self.emit(SessionEvent::Warning {
                        message: format!(
                            "the proposal of {} is uncertain ({error}); its lease will lapse",
                            task.id.0
                        ),
                    });
                    Ending::Uncertain
                }
            }
            Ok(Err(error)) if error.code == "STALE_LEASE" => self.lost(task),
            Ok(Err(error)) => {
                self.release(keeper, task, format!("the proposal was refused: {error}"))
                    .await
            }
        }
    }

    async fn interrupted(&self, keeper: &Keeper, task: &Task, interrupt: Interrupt) -> Ending {
        match Finish::from(interrupt) {
            Finish::Lost => self.lost(task),
            Finish::Release { reason, .. } => self.release(keeper, task, reason).await,
            Finish::Abort | Finish::Propose | Finish::Reported => {
                self.release(keeper, task, "the runner was stopped".to_owned())
                    .await
            }
        }
    }

    fn lost(&self, task: &Task) -> Ending {
        self.emit(SessionEvent::LeaseLost { task_id: task.id });
        Ending::Lost
    }

    /// Gives the task back. A lease that already ended needs nothing more.
    async fn release(&self, keeper: &Keeper, task: &Task, reason: String) -> Ending {
        let key = derived_key(
            "runner-release",
            &[&task.id.0.to_string(), &task.epoch.to_string()],
        );
        let deadline = keeper
            .lease
            .expires_at
            .checked_sub(EXPIRY_MARGIN)
            .unwrap_or_else(Instant::now);
        let request = ReleaseTaskRequest {
            lease_epoch: task.epoch,
        };
        let api = self.api.clone();
        match retry(Some(deadline), || api.release_task(task.id, &request, &key)).await {
            Ok(_) => self.emit(SessionEvent::Released {
                task_id: task.id,
                reason,
            }),
            Err(error) if error.http_status == Some(409) => self.emit(SessionEvent::Released {
                task_id: task.id,
                reason: format!("{reason}; the lease had already ended"),
            }),
            Err(error) => self.emit(SessionEvent::Warning {
                message: format!(
                    "could not release {} ({reason}): {error}; its lease will lapse",
                    task.id.0
                ),
            }),
        }
        Ending::Released
    }

    /// Refuses to publish a change that contains the value of a secret the
    /// task was given: a harness that copies one into a file or a commit
    /// message would otherwise leak it to the repository (ADR 0019). Nothing is
    /// pushed; the message names the secrets, never their values.
    async fn refuse_leaks(
        &self,
        task: &Task,
        worktree: &crate::git::Worktree,
    ) -> Result<(), crate::git::GitError> {
        let Some(live) = self.shared.live_of(&self.credentials.name) else {
            return Ok(());
        };
        let added = worktree.added_text_since(&task.base_sha).await?;
        let leaked = live.redactor().leaks(&added);
        if leaked.is_empty() {
            return Ok(());
        }
        Err(crate::git::GitError::Failed {
            args: "push".to_owned(),
            message: format!(
                "the change contains the value of {}: remove it and commit again; \
                 nothing was pushed",
                leaked.join(", ")
            ),
        })
    }

    /// Commits and pushes what a session that stops leaves, so the work is not
    /// lost; returns the commit pushed.
    async fn push_work(&self, task: &Task, checkout: &Checkout) -> Option<String> {
        let worktree = &checkout.worktree;
        let credential = self.git_credential(task.detail.repository.id);
        let mut pushing_at = None;
        let result = async {
            if self.shared.config.runner.commit_leftovers && worktree.is_dirty().await? {
                let message = format!(
                    "Work in progress on {}\n\nCommitted by magentos run when the session stopped.",
                    task.detail.task.title
                );
                worktree
                    .commit_all(
                        &message,
                        self.shared.config.runner.commit_hooks,
                        &checkout.identity,
                    )
                    .await?;
            }
            if worktree.commits_since(&task.base_sha).await? == 0 {
                return Ok(None);
            }
            pushing_at = Some(task.started(AttemptPhase::Push));
            self.refuse_leaks(task, worktree).await?;
            checkout
                .repo
                .push(worktree, &task.base_sha, &credential)
                .await
                .map(Some)
        }
        .await;
        match (&result, pushing_at) {
            (Ok(Some(_)), Some(at)) => task.phase(AttemptPhase::Push, at, true),
            (Err(_), Some(at)) => task.phase(AttemptPhase::Push, at, false),
            _ => {}
        }
        match result {
            Ok(Some(sha)) => {
                self.emit(SessionEvent::Pushed {
                    branch: task.branch.clone(),
                    sha: sha.clone(),
                });
                Some(sha)
            }
            Ok(None) => None,
            Err(error) => {
                self.emit(SessionEvent::Warning {
                    message: format!("could not push the work left on {}: {error}", task.branch),
                });
                None
            }
        }
    }

    /// Removes the worktree unless kept, and its local branch only when every
    /// commit on it was pushed.
    async fn cleanup(
        &self,
        task: &Task,
        checkout: Option<&Checkout>,
        ending: Ending,
        pushed: Option<String>,
    ) {
        let record = self
            .shared
            .runs_dir(&self.credentials.name)
            .join(RECORD_FILE);
        let _ = tokio::fs::remove_file(record).await;
        let Some(Checkout { repo, worktree, .. }) = checkout else {
            return;
        };
        let keep = match self.shared.config.runner.keep_worktree {
            KeepWorktree::Always => true,
            KeepWorktree::Never => false,
            KeepWorktree::OnFailure => ending != Ending::Proposed,
        };
        if keep {
            if let Some(container) = worktree.container().filter(|_| worktree.is_remote()) {
                container.keep_workspace();
            }
            self.emit(SessionEvent::Kept {
                worktree: worktree.path.clone(),
            });
            return;
        }
        let head = worktree.head().await.ok();
        let nothing_new = worktree
            .commits_since(&task.base_sha)
            .await
            .is_ok_and(|count| count == 0);
        let delete_branch =
            task.verifies().is_some() || nothing_new || (pushed.is_some() && pushed == head);
        if let Err(error) = repo.remove_worktree(worktree, delete_branch).await {
            self.emit(SessionEvent::Warning {
                message: format!("could not remove {}: {error}", worktree.path.display()),
            });
        }
    }
}

/// A claimed task and where its files go.
struct Task {
    id: TaskId,
    epoch: i64,
    branch: String,
    base_sha: String,
    run_dir: PathBuf,
    /// Names the task's attempt in its directories and container.
    slug: String,
    detail: TaskDetailResponse,
    /// Tells analytics how the attempt goes.
    reporter: Reporter,
    /// The loop the server pinned to the attempt, when it sent one.
    attempt_loop: Option<LoopPin>,
}

impl Task {
    /// Whether the task is a discussion, worked read-only.
    fn discussion(&self) -> bool {
        self.detail.task.kind.is_read_only()
    }

    /// The change the task tests or reviews, when it does.
    fn verifies(&self) -> Option<&VerifiedChange> {
        self.detail
            .verifies
            .as_ref()
            .filter(|_| self.detail.task.kind.is_verification())
    }

    /// Says that `phase` starts now, and returns when.
    fn started(&self, phase: AttemptPhase) -> DateTime<Utc> {
        let at = Utc::now();
        self.reporter.phase_started(self.id, self.epoch, phase, at);
        at
    }

    fn phase(&self, phase: AttemptPhase, started_at: DateTime<Utc>, succeeded: bool) {
        self.reporter
            .phase(self.id, self.epoch, phase, started_at, succeeded);
    }
}

/// How a task went, for the session's own bookkeeping.
struct Outcome {
    fast_crash: bool,
    unprepared: Option<String>,
}

/// A task's repository, ready to work in.
struct Checkout {
    repo: Arc<GitRepo>,
    worktree: Worktree,
    /// The host's configuration with the repository's.
    config: Config,
    /// The prompt template.
    template: String,
    /// Who the task's commits are by.
    identity: Identity,
    /// The task's kit, when the repository has kits on.
    kit: Option<crate::kit::KitRun>,
    /// Where the repository's top-level files can be read on the host: the
    /// worktree, or a copy of them when the clone is in the container.
    files_dir: PathBuf,
    /// Where installed tools are kept.
    tools_root: PathBuf,
}

/// What to do once the work stopped.
enum Finish {
    Propose,
    /// A test or a review reported, which ended the task on the server.
    Reported,
    Release {
        reason: String,
        fast_crash: bool,
    },
    Lost,
    Abort,
}

impl Finish {
    fn release(reason: String) -> Self {
        Self::Release {
            reason,
            fast_crash: false,
        }
    }
}

impl From<Interrupt> for Finish {
    fn from(interrupt: Interrupt) -> Self {
        match interrupt {
            Interrupt::Lost => Self::Lost,
            Interrupt::Stopped(StopReason::Idle) => {
                Self::release("the session showed no activity for the idle timeout".to_owned())
            }
            Interrupt::Stopped(StopReason::MaxDuration) => {
                Self::release("the task took longer than the maximum duration".to_owned())
            }
            Interrupt::Abort => Self::Abort,
        }
    }
}

/// How the task ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ending {
    Proposed,
    Released,
    Lost,
    Uncertain,
}

/// Why the keeper stopped a step.
#[derive(Debug)]
enum Interrupt {
    Lost,
    Stopped(StopReason),
    Abort,
}

/// What the keeper samples while a step runs.
struct Watch<'a> {
    worktree: Option<&'a Worktree>,
    output: Option<Arc<AtomicU64>>,
    /// The runner itself is working, which counts as activity.
    busy: bool,
}

impl Watch<'_> {
    fn busy() -> Self {
        Self {
            worktree: None,
            output: None,
            busy: true,
        }
    }
}

/// Keeps one lease alive while the session is active.
struct Keeper {
    api: ApiClient,
    shared: Arc<Shared>,
    agent: String,
    task_id: TaskId,
    policy: Policy,
    lease: Lease,
    claimed_at: Instant,
    last_activity: Instant,
    probe: ActivityProbe,
    shutdown: watch::Receiver<Shutdown>,
    signals: watch::Receiver<AgentSignals>,
    lease_watch: LeaseWatch,
    /// Whether a signalled loss is acted on: not while publishing, which
    /// ends the lease itself.
    listening: bool,
}

impl Keeper {
    /// Runs `step` while sampling activity and renewing the lease; stops it
    /// when the lease cannot be kept or the runner aborts.
    async fn guard<T>(
        &mut self,
        step: impl Future<Output = T>,
        watch: Watch<'_>,
    ) -> Result<T, Interrupt> {
        tokio::pin!(step);
        loop {
            if *self.shutdown.borrow() == Shutdown::Abort {
                return Err(Interrupt::Abort);
            }
            let now = Instant::now();
            let wake =
                match self
                    .policy
                    .decide(&self.lease, self.claimed_at, self.last_activity, now)
                {
                    Decision::Stop(reason) => return Err(Interrupt::Stopped(reason)),
                    Decision::Renew => {
                        self.renew_unless_aborted().await?;
                        continue;
                    }
                    Decision::Wait(at) => at,
                };
            tokio::select! {
                output = &mut step => return Ok(output),
                () = sleep_until(wake) => self.sample(&watch).await,
                Ok(()) = self.signals.changed(), if self.listening => {
                    let held = HeldLease {
                        task_id: self.task_id,
                        lease_epoch: self.lease.epoch,
                    };
                    let signals = self.signals.borrow_and_update().clone();
                    // The renewal says whether the signal is right.
                    if self.lease_watch.gone(&signals, held) {
                        self.renew_unless_aborted().await?;
                    }
                }
                changed = self.shutdown.changed() => {
                    if changed.is_err() {
                        return Err(Interrupt::Abort);
                    }
                }
            }
        }
    }

    /// Renews, giving up at once when the runner aborts.
    async fn renew_unless_aborted(&mut self) -> Result<(), Interrupt> {
        let mut shutdown = self.shutdown.clone();
        tokio::select! {
            renewed = self.renew() => renewed,
            _ = shutdown.wait_for(|shutdown| *shutdown == Shutdown::Abort) => {
                Err(Interrupt::Abort)
            }
        }
    }

    async fn sample(&mut self, watch: &Watch<'_>) {
        if watch.busy {
            self.last_activity = Instant::now();
            return;
        }
        let Some(worktree) = watch.worktree else {
            return;
        };
        let (Ok(head), Ok(changes)) = (worktree.head().await, worktree.change_digest().await)
        else {
            return;
        };
        let output_lines = watch
            .output
            .as_ref()
            .map_or(0, |lines| lines.load(Ordering::Relaxed));
        if self.probe.observe(Sample {
            head,
            changes,
            output_lines,
        }) {
            self.last_activity = Instant::now();
        }
    }

    async fn renew(&mut self) -> Result<(), Interrupt> {
        let key = derived_key(
            "runner-renew",
            &[
                &self.task_id.0.to_string(),
                &self.lease.epoch.to_string(),
                &self.lease.renewals.to_string(),
            ],
        );
        let request = RenewTaskRequest {
            lease_epoch: self.lease.epoch,
            requested_lease_seconds: None,
        };
        let deadline = self
            .lease
            .expires_at
            .checked_sub(EXPIRY_MARGIN)
            .unwrap_or_else(Instant::now);
        let sent = Instant::now();
        let sent_at = Utc::now();
        let api = self.api.clone();
        let task_id = self.task_id;
        match retry(Some(deadline), || api.renew_task(task_id, &request, &key)).await {
            Ok(response) => {
                self.lease = self.lease.renewed(&response, sent, sent_at);
                self.shared.emit(
                    &self.agent,
                    SessionEvent::Renewed {
                        epoch: self.lease.epoch,
                        lease: self
                            .lease
                            .expires_at
                            .saturating_duration_since(Instant::now()),
                    },
                );
                Ok(())
            }
            Err(error) => {
                self.shared.emit(
                    &self.agent,
                    SessionEvent::Warning {
                        message: format!("could not renew the lease: {error}"),
                    },
                );
                Err(Interrupt::Lost)
            }
        }
    }
}

/// `wait` give or take a fifth, so sessions started together drift apart.
fn jitter(wait: Duration) -> Duration {
    wait.mul_f64(rand::thread_rng().gen_range(0.8..1.2))
}

/// The capacity a task with `requirements` reserves while it runs.
fn reservation(requirements: &BTreeMap<String, String>) -> BTreeMap<String, Quantity> {
    let mut reserved: BTreeMap<String, Quantity> = BTreeMap::new();
    for (key, value) in requirements {
        let Some(capability) = CapabilityKey::required_by(key) else {
            continue;
        };
        if let Ok(Constraint::Reserve(quantity)) = Constraint::parse(capability.kind, value) {
            let total = reserved.entry(capability.name).or_default();
            *total = total.saturating_add(quantity);
        }
    }
    reserved
}

/// Opens a parcel into what the session holds. A part the task needs that did
/// not arrive stops the attempt; one it does not need only goes missing.
fn open_parcel(
    task: &Task,
    key: &magentos_crypto::RecipientKey,
    parcel: magentos_contracts::TaskParcelResponse,
) -> Result<TaskEnvironment, String> {
    use magentos_contracts::{ParcelPartStatus, ParcelSecrets};

    if let Some(part) = parcel.parts.iter().find(|part| {
        part.needed
            && matches!(
                part.status,
                ParcelPartStatus::Failed | ParcelPartStatus::Withheld
            )
    }) {
        return Err(format!(
            "the task's parcel is missing a part it needs ({:?}): {}. \
             Trust this host with `magentos runner-hosts trust` if it should receive secrets",
            part.name,
            part.message.as_deref().unwrap_or("no reason given")
        ));
    }
    let secrets = match parcel.secrets {
        ParcelSecrets::Plain { secrets } => secrets,
        ParcelSecrets::Sealed {
            ephemeral_public,
            envelope,
        } => {
            let sealed = magentos_crypto::SealedBox {
                ephemeral_public: magentos_contracts::parse_recipient(&ephemeral_public)
                    .ok_or("the parcel's sealing key is malformed")?,
                envelope: magentos_crypto::Envelope::from_bytes(
                    magentos_contracts::decode_hex(&envelope)
                        .ok_or("the parcel's sealed secrets are malformed")?,
                ),
            };
            let context = magentos_crypto::Context::new("parcel.secrets")
                .with(task.id.0.to_string())
                .with(task.epoch.to_string());
            let plaintext = magentos_crypto::open_sealed(key, &context, &sealed)
                .map_err(|error| format!("cannot open the task's sealed secrets: {error}"))?;
            serde_json::from_slice(&plaintext)
                .map_err(|error| format!("the task's secrets are malformed: {error}"))?
        }
    };
    let skills_arrived = parcel.parts.iter().any(|part| {
        part.name == magentos_contracts::ParcelPartName::Skills
            && part.status == ParcelPartStatus::Ok
    });
    let environment = TaskEnvironment::with_variables(parcel.variables, secrets);
    Ok(if skills_arrived {
        environment.with_skills(parcel.skills)
    } else {
        environment
    })
}
