//! The console's state and the one function that changes it.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use magentos_client::ApiError;
use magentos_contracts::{
    AgentCommand, AgentId, AgentResponse, ChangeId, ChangeLogCommit, ChangeLogEntry,
    ChangeLogEntryId, ChangeResponse, ConnectionId, ConnectionOwner, ConnectionResponse,
    DeadLetterResponse, DeviceAuthorizationPollResponse, DeviceAuthorizationResponse,
    DevicePollStatus, DocumentKey, FlowRunStatus, RepositoryId, ResourceKind, ScopeRef, TagKey,
    TagSelector, TaskId, TaskListItem, TrackerIssue, capability,
};
use magentos_contracts::{
    ProjectOwner, normalize_email, validate_max_lease_seconds, validate_name,
};
use magentos_ops::{Danger, IssueLink, NewResource, Operation};
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use super::{
    action::{Action, Mode, View},
    attention::{self, Item, ItemKey, Kind, short_id},
    catalog::{self, Destination, Node},
    connect::{self, Authorization, Method, Stage},
    cursor::Cursor,
    diff::{self, LineKind},
    filter::Filter,
    graph,
    live::{Live, LiveEvent, Watch},
    palette,
    query::{Answer, MAX_TASK_PAGES, PlannedMove, Query, Scope, TaskList, TaskPages},
    store::{Fetch, Store},
    sync,
};

/// How long a message stays in the status line.
const TOAST_SECONDS: i64 = 6;
/// What the operator types to confirm deleting.
pub const DESTRUCTIVE_WORD: &str = "delete";
/// What the operator types to confirm disabling an agent.
pub const DISABLE_WORD: &str = "disable";
/// Prefix of the idempotency keys the console generates.
const SURFACE: &str = "tui";

/// Something that happened: an intent, an answer, or the clock.
#[derive(Debug)]
pub enum Msg {
    Action(Action),
    Fetched {
        fetch: Fetch,
        result: Result<Answer, ApiError>,
    },
    Ran {
        operation: Operation,
        key: String,
        result: Result<Value, ApiError>,
    },
    Stream(StreamEvent),
    Live(LiveEvent),
    Tick(DateTime<Utc>),
    /// The API began a device authorization, or refused to.
    DeviceStarted(Result<DeviceAuthorizationResponse, ApiError>),
    /// The API answered a poll of device authorization `id`.
    DevicePolled {
        id: Uuid,
        result: Result<DeviceAuthorizationPollResponse, ApiError>,
    },
    /// The browser flow listens for the redirect and has the page to open.
    BrowserStarted(Url),
    /// The authorization ended: the connection it made, or why the browser
    /// flow made none.
    Connected(Result<ConnectionResponse, String>),
}

/// What the change log stream reported.
#[derive(Debug)]
pub enum StreamEvent {
    Connected,
    Commit(Box<ChangeLogCommit>),
    /// Something committed that this console cannot decode, such as from a
    /// newer API: everything shown may have changed.
    Unreadable,
    /// The connection dropped; the stream reconnects on its own.
    Lost(String),
    /// Reconnecting failed for now; the stream keeps trying.
    Retrying(String),
    /// The stream stopped for good.
    Ended(ApiError),
}

/// I/O the runtime performs for the core.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Fetch(Fetch),
    Run {
        operation: Operation,
        key: String,
    },
    /// Start following the change log, replacing any earlier stream.
    Follow,
    /// Stream what is named, replacing the earlier watch; `None` stops it.
    Watch(Option<Watch>),
    /// Put text on the clipboard of the operator's terminal.
    Copy(String),
    /// Begin authorizing a connection named `name` for `owner`. The browser
    /// flow then runs to its end on its own, replacing any earlier one.
    Authorize {
        method: Method,
        owner: ConnectionOwner,
        name: String,
    },
    /// Ask whether the operator agreed to device authorization `id`.
    PollDevice(Uuid),
    /// Stop the browser flow and free its port.
    CancelBrowser,
    /// Open a page in the operator's browser.
    Open(Url),
}

/// Where the live updates stand.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamStatus {
    Connecting,
    Live,
    Reconnecting(String),
    Down(String),
}

/// One screen on the navigation stack.
#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    Home(Box<Home>),
    Task(TaskView),
    Change(ChangeView),
    /// A lease whose holder may have stopped: release it, or wait.
    Lease(LeaseView),
    /// A task's attempt as it runs.
    Attempt(AttemptView),
    /// The open issues of a repository's tracker, to make tasks of.
    Import(ImportView),
    Help,
}

/// The home screen: what needs the operator, and every task.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Home {
    /// The top-level view shown.
    pub view: View,
    pub pane: Pane,
    /// Selection in the needs-you list.
    pub needs: Cursor<ItemKey>,
    /// Selection in the task list.
    pub tasks: Cursor<TaskId>,
    /// Selection in the list of open changes.
    pub changes: Cursor<ChangeId>,
    /// Selection in the integration queues.
    pub queues: Cursor<ChangeId>,
    /// Selection in the dependency graph.
    pub graph: Cursor<TaskId>,
    /// Selection in the agent list.
    pub agents: Cursor<AgentId>,
    /// Selection in the runners view.
    pub runners: Cursor<AgentId>,
    /// Selection in the log.
    pub log: Cursor<ChangeLogEntryId>,
    /// Selection in the dead letters.
    pub dead_letters: Cursor<Uuid>,
    /// Selection in the catalog tree.
    pub catalog: Cursor<Node>,
    /// Selection in the connections.
    pub connections: Cursor<ConnectionId>,
    /// Selection in the documents.
    pub documents: Cursor<DocumentKey>,
    /// A connection just made, to select once it is listed.
    pub arriving: Option<ConnectionId>,
    /// What the task list is filtered by.
    pub filter: Filter,
    /// Pages of the task list to load beyond the first.
    pub more_pages: u8,
    /// The last task list that answered, shown while another one loads.
    pub shown: Option<TaskList>,
}

/// The lists of the top-level views.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Pane {
    #[default]
    NeedsYou,
    Tasks,
    Agents,
    Runners,
    Changes,
    Log,
    DeadLetters,
    Queues,
    Graph,
    Catalog,
    Connections,
    Analytics,
    Documents,
}

impl Pane {
    /// The panes of `view`, in `tab` order.
    pub fn of(view: View) -> &'static [Pane] {
        match view {
            View::Home => &[Pane::NeedsYou, Pane::Tasks, Pane::Agents],
            View::Tasks => &[Pane::Tasks],
            View::Changes => &[Pane::Changes],
            View::Agents => &[Pane::Agents],
            View::Runners => &[Pane::Runners],
            View::Log => &[Pane::Log],
            View::Report => &[Pane::DeadLetters],
            View::Queues => &[Pane::Queues],
            View::Graph => &[Pane::Graph],
            View::Catalog => &[Pane::Catalog],
            View::Connections => &[Pane::Connections],
            View::Analytics => &[Pane::Analytics],
            View::Documents => &[Pane::Documents],
        }
    }
}

/// The output of one task's attempt.
#[derive(Clone, Debug, PartialEq)]
pub struct AttemptView {
    pub task: TaskId,
    /// Lines scrolled up from the end; 0 follows the output.
    pub back: usize,
}

/// A leased task whose holder may have stopped.
#[derive(Clone, Debug, PartialEq)]
pub struct LeaseView {
    pub task: TaskId,
    /// Selection in the task's timeline.
    pub history: Cursor<ChangeLogEntryId>,
}

impl LeaseView {
    /// The lease screen of `task`.
    pub fn new(task: TaskId) -> Self {
        Self {
            task,
            history: Cursor::default(),
        }
    }
}

/// One task in detail.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskView {
    pub id: TaskId,
    pub tab: Tab,
    /// Selection in the changes tab.
    pub changes: Cursor<ChangeId>,
    /// Selection in the history tab.
    pub history: Cursor<ChangeLogEntryId>,
}

impl TaskView {
    /// A task screen on its first tab.
    pub fn new(id: TaskId) -> Self {
        Self {
            id,
            tab: Tab::default(),
            changes: Cursor::default(),
            history: Cursor::default(),
        }
    }
}

/// One change of a task in detail, to review it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeView {
    pub id: ChangeId,
    /// The task the change was proposed for.
    pub task: TaskId,
    /// Selection in the change's history.
    pub history: Cursor<ChangeLogEntryId>,
    /// Which list the movement keys move through.
    pub focus: ChangeFocus,
    /// First line of the diff shown.
    pub scroll: usize,
    /// Whether the diff has the whole screen.
    pub wide: bool,
}

/// The lists of the change screen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ChangeFocus {
    #[default]
    Diff,
    History,
}

/// The open issues of one repository's tracker.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportView {
    pub repository: RepositoryId,
    /// Selection among the issues, by external ID.
    pub issues: Cursor<String>,
}

impl ImportView {
    pub fn new(repository: RepositoryId) -> Self {
        Self {
            repository,
            issues: Cursor::default(),
        }
    }
}

impl ChangeView {
    /// A change screen for change `id` of `task`.
    pub fn new(id: ChangeId, task: TaskId) -> Self {
        Self {
            id,
            task,
            history: Cursor::default(),
            focus: ChangeFocus::Diff,
            scroll: 0,
            wide: false,
        }
    }
}

/// The lists of the task screen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Changes,
    History,
    /// The flow the task runs, and the step it waits on.
    Flow,
}

/// What an agent is doing, from its lease and its open changes.
#[derive(Debug)]
pub enum Activity<'a> {
    /// Its tokens stopped working at this time.
    Disabled(DateTime<Utc>),
    /// Its lease on the task ran out while the task still counts as leased.
    Lapsed(&'a TaskListItem),
    /// It holds the task's lease but let the time to renew pass.
    Silent(&'a TaskListItem),
    /// It holds the task's lease and renews it in time.
    Working(&'a TaskListItem),
    /// It holds no lease and a change it proposed is still open.
    Waiting(&'a ChangeResponse),
    /// It holds nothing the console can see.
    Idle,
}

/// A question the console asks before acting.
#[derive(Clone, Debug, PartialEq)]
pub enum Prompt {
    /// Confirm an operation, which runs under `key` once confirmed.
    Confirm {
        /// Boxed: an operation is far larger than the other prompts.
        operation: Box<Operation>,
        key: String,
        /// What the operator typed, for a destructive operation.
        typed: String,
    },
    /// Read a line of text.
    Input { purpose: Purpose, text: String },
    /// Wait while the operator authorizes a connection at the provider.
    /// Boxed: it is far larger than the other prompts.
    Authorize(Box<Authorization>),
}

/// What a line of text is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    Filter,
    SetTag(TaskId),
    RemoveTag(TaskId),
    Command,
    /// A message to an attempt, by task and lease epoch.
    Message(TaskId, i64),
    /// The note of an approval of a change.
    Approve(ChangeId),
    /// The note of a rejection of a change.
    Reject(ChangeId),
    /// The title of a new task in a repository.
    NewTask(RepositoryId),
    /// What to create under a catalog row, or at the top.
    NewChild(Option<Node>),
    /// A catalog row's new name.
    Rename(Node),
    /// A project's or repository's settings.
    Edit(Node),
    /// Where a catalog row moves.
    Move(Node),
    /// The name of a connection to make, and whose it is: the owner of this
    /// row unless the text names one.
    Connect(Method, Option<Node>),
}

/// A message in the status line.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub until: DateTime<Utc>,
}

/// The whole console state.
#[derive(Debug)]
pub struct App {
    pub store: Store,
    /// The part of the system shown.
    pub scope: Scope,
    /// Navigation stack; the home screen is always at the bottom.
    pub screens: Vec<Screen>,
    pub prompt: Option<Prompt>,
    pub stream: StreamStatus,
    pub toast: Option<Toast>,
    pub now: DateTime<Utc>,
    /// Operations sent and not answered yet, by key.
    pub running: Vec<(Operation, String)>,
    /// The last operation that failed in a way a retry may fix.
    pub retry: Option<(Operation, String)>,
    /// Silent leases the operator chose to let lapse, by task and epoch:
    /// they leave the needs-you list until they lapse.
    pub waiting: Vec<(TaskId, i64)>,
    /// What the attempt streams last said.
    pub live: Live,
    /// What the runtime was last asked to stream.
    watched: Option<Watch>,
    pub quit: bool,
}

impl App {
    /// A console showing the home screen at `now`.
    pub fn new(now: DateTime<Utc>) -> Self {
        Self {
            store: Store::default(),
            scope: Scope::default(),
            screens: vec![Screen::Home(Box::default())],
            prompt: None,
            stream: StreamStatus::Connecting,
            toast: None,
            now,
            running: Vec::new(),
            retry: None,
            waiting: Vec::new(),
            live: Live::default(),
            watched: None,
            quit: false,
        }
    }

    /// The I/O to start with: follow the change log and read the home screen.
    pub fn start(&mut self) -> Vec<Effect> {
        let mut effects = vec![Effect::Follow];
        effects.extend(self.refresh());
        effects
    }

    /// Applies one message and returns the I/O it calls for.
    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        let mut effects = match msg {
            Msg::Action(action) => self.act(action),
            Msg::Fetched { fetch, result } => {
                self.store.answer(fetch, result);
                Vec::new()
            }
            Msg::Ran {
                operation,
                key,
                result,
            } => self.ran(operation, &key, result),
            Msg::Stream(event) => self.streamed(event),
            Msg::Live(event) => {
                self.live.apply(event);
                Vec::new()
            }
            Msg::Tick(now) => {
                self.now = now;
                if self.toast.as_ref().is_some_and(|toast| toast.until <= now) {
                    self.toast = None;
                }
                match &mut self.prompt {
                    Some(Prompt::Authorize(authorization)) => authorization
                        .due(now)
                        .map(Effect::PollDevice)
                        .into_iter()
                        .collect(),
                    _ => Vec::new(),
                }
            }
            Msg::DeviceStarted(result) => self.device_started(result),
            Msg::DevicePolled { id, result } => self.device_polled(id, result),
            Msg::BrowserStarted(url) => self.browser_started(url),
            Msg::Connected(result) => self.connected(result),
        };
        self.remember_shown();
        self.settle();
        effects.extend(self.refresh());
        effects.extend(self.rewatch());
        effects
    }

    /// Streams what the screen shows, when that changed.
    fn rewatch(&mut self) -> Option<Effect> {
        let watch = match self.screen() {
            Screen::Attempt(view) => Some(Watch::Attempt(view.task)),
            Screen::Home(home) if home.view == View::Runners => Some(Watch::Fleet),
            Screen::Home(home) if home.view == View::Analytics => Some(Watch::Analytics),
            _ => None,
        };
        if watch == self.watched {
            return None;
        }
        self.watched = watch;
        if matches!(watch, Some(Watch::Attempt(_))) {
            self.live.clear_attempt();
        }
        self.live.error = None;
        Some(Effect::Watch(watch))
    }

    /// Which key bindings apply.
    pub fn mode(&self) -> Mode {
        match self.screen() {
            _ if self.prompt.is_some() => Mode::Prompt,
            Screen::Home(home) if home.view == View::Catalog => Mode::Catalog,
            Screen::Home(home) if home.view == View::Connections => Mode::Connections,
            _ => Mode::Normal,
        }
    }

    /// The screen on top of the stack.
    pub fn screen(&self) -> &Screen {
        self.screens
            .last()
            .expect("the home screen is never closed")
    }

    /// Whether `GET /v1/me` offers `capability`. Unknown until it answers.
    pub fn can(&self, capability: &str) -> bool {
        self.store
            .me()
            .is_some_and(|me| me.capabilities.iter().any(|offered| offered == capability))
    }

    /// What waits on the operator now, in scope, whatever the list shows.
    pub fn needs(&self) -> Vec<Item> {
        let title = |id: TaskId| {
            self.listed_task(id)
                .map_or_else(|| short_id(id.0), |item| item.task.title.clone())
        };
        let mut items = attention::needs_you(
            self.store.attention(self.scope),
            self.store.open_changes(self.scope),
            title,
            self.now,
        );
        items.retain(|item| match item.kind {
            Kind::Silent { lease_epoch, .. } => {
                !self.waiting.contains(&(item.task_id, lease_epoch))
            }
            _ => true,
        });
        items
    }

    /// The agents of the projects in scope.
    pub fn agents(&self) -> &[AgentResponse] {
        self.store.agents(self.scope)
    }

    /// The agent `id`, once the agents were read.
    pub fn agent(&self, id: AgentId) -> Option<&AgentResponse> {
        self.agents().iter().find(|agent| agent.id == id)
    }

    /// How the console names agent `id`: its name, or its short ID until the
    /// agents are read.
    pub fn agent_name(&self, id: AgentId) -> String {
        self.agent(id)
            .map_or_else(|| short_id(id.0), |agent| agent.name.clone())
    }

    /// How the console names user `id`: their name, or their short ID until
    /// the catalog is read.
    pub fn user_name(&self, id: magentos_contracts::UserId) -> String {
        self.store
            .catalog()
            .and_then(|catalog| catalog.user(id))
            .map_or_else(|| short_id(id.0), |user| user.name.clone())
    }

    /// The task agent `id` holds a lease on, among the tasks read.
    pub fn held_by(&self, id: AgentId) -> Option<&TaskListItem> {
        let loaded = self.loaded_tasks().map(|pages| pages.tasks.as_slice());
        self.store
            .attention(self.scope)
            .iter()
            .chain(loaded.unwrap_or_default())
            .find(|item| {
                matches!(item.task.status.as_str(), "claimed" | "running")
                    && item
                        .lease
                        .as_ref()
                        .is_some_and(|lease| lease.holder_id == id)
            })
    }

    /// What agent `agent` is doing, as far as the console can tell.
    pub fn activity(&self, agent: &AgentResponse) -> Activity<'_> {
        if let Some(at) = agent.disabled_at {
            return Activity::Disabled(at);
        }
        if let Some(item) = self.held_by(agent.id) {
            let lease = item.lease.as_ref().expect("held_by finds leased tasks");
            return if lease.expires_at <= self.now {
                Activity::Lapsed(item)
            } else if lease.renew_before().is_some_and(|due| due <= self.now) {
                Activity::Silent(item)
            } else {
                Activity::Working(item)
            };
        }
        let waiting = self
            .store
            .open_changes(self.scope)
            .iter()
            .rev()
            .find(|change| change.proposed_by == agent.id);
        match waiting {
            Some(change) => Activity::Waiting(change),
            None => Activity::Idle,
        }
    }

    /// The open change of a task, newest first, if it has one.
    pub fn open_change(&self, task: TaskId) -> Option<&ChangeResponse> {
        self.store
            .open_changes(self.scope)
            .iter()
            .rev()
            .find(|change| change.task_id == task)
    }

    /// The lease a lease screen shows: from the task read in detail, or as
    /// listed.
    pub fn lease_of(&self, task: TaskId) -> Option<&magentos_contracts::LeaseResponse> {
        self.store
            .task(task)
            .and_then(|detail| detail.lease.as_ref())
            .or_else(|| self.listed_task(task)?.lease.as_ref())
    }

    /// Answers the task list and the tasks that may need the operator with
    /// `tasks`, as if the API had.
    #[cfg(test)]
    pub fn seed_tasks(&mut self, tasks: Vec<TaskListItem>) {
        self.store.seed(
            Query::Attention(self.scope),
            Answer::Attention(tasks.clone()),
        );
        let pages = TaskPages { tasks, more: false };
        self.store
            .seed(Query::Tasks(self.task_list()), Answer::Tasks(pages));
    }

    /// The home screen, always at the bottom of the stack.
    pub fn home(&self) -> &Home {
        match self.screens.first() {
            Some(Screen::Home(home)) => home,
            _ => unreachable!("the home screen is never closed"),
        }
    }

    fn home_mut(&mut self) -> &mut Home {
        match self.screens.first_mut() {
            Some(Screen::Home(home)) => home,
            _ => unreachable!("the home screen is never closed"),
        }
    }

    /// The task list the scope and filter ask for.
    pub fn task_list(&self) -> TaskList {
        let home = self.home();
        TaskList {
            scope: self.scope,
            status: home.filter.status.clone(),
            tag: home.filter.tag.clone(),
            pages: 1 + home.more_pages,
        }
    }

    /// The loaded task list: the one asked for, or while it loads, the one
    /// shown before.
    pub fn loaded_tasks(&self) -> Option<&TaskPages> {
        self.store.task_list(&self.task_list()).or_else(|| {
            let shown = self.home().shown.as_ref()?;
            self.store.task_list(shown)
        })
    }

    /// The loaded tasks the filter's words keep, oldest first.
    pub fn visible_tasks(&self) -> Vec<&TaskListItem> {
        let filter = &self.home().filter;
        self.loaded_tasks()
            .map(|pages| {
                pages
                    .tasks
                    .iter()
                    .filter(|item| filter.matches(item))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A task the console has read in a list.
    pub fn listed_task(&self, id: TaskId) -> Option<&TaskListItem> {
        let loaded = self.loaded_tasks().map(|pages| pages.tasks.as_slice());
        loaded
            .unwrap_or_default()
            .iter()
            .chain(self.store.attention(self.scope))
            .find(|item| item.task.id == id)
    }

    /// How the scope reads in the header; `None` for everything.
    pub fn scope_label(&self) -> Option<String> {
        let name =
            |found: Option<&str>, id: Uuid| found.map_or_else(|| short_id(id), str::to_owned);
        match (self.scope.project, self.scope.repository) {
            (_, Some(repository)) => {
                let found = self
                    .store
                    .repositories()
                    .iter()
                    .find(|candidate| candidate.id == repository);
                Some(format!(
                    "repo {}",
                    name(found.map(|found| found.name.as_str()), repository.0)
                ))
            }
            (Some(project), None) => {
                let found = self
                    .store
                    .projects()
                    .iter()
                    .find(|candidate| candidate.id == project);
                Some(format!(
                    "project {}",
                    name(found.map(|found| found.name.as_str()), project.0)
                ))
            }
            (None, None) => None,
        }
    }

    /// The task the operator's next action applies to.
    pub fn selected_task(&self) -> Option<TaskId> {
        match self.screen() {
            Screen::Home(home) => match home.pane {
                Pane::NeedsYou => self.selected_need(home).map(|item| item.task_id),
                Pane::Tasks => {
                    let tasks = self.visible_tasks();
                    tasks
                        .get(home.tasks.index(tasks.iter().map(|item| item.task.id)))
                        .map(|item| item.task.id)
                }
                Pane::Agents => {
                    let agent = self.selected_agent()?;
                    self.held_by(agent).map(|item| item.task.id)
                }
                Pane::Runners => {
                    let agent = self.selected_agent()?;
                    self.live.attempt_of(agent).map(|attempt| attempt.task_id)
                }
                Pane::Changes | Pane::Queues => {
                    self.selected_change(home).map(|change| change.task_id)
                }
                Pane::Graph => {
                    let ids = self.graph_ids();
                    ids.get(home.graph.index(ids.iter().copied())).copied()
                }
                Pane::Log
                | Pane::DeadLetters
                | Pane::Catalog
                | Pane::Connections
                | Pane::Documents
                | Pane::Analytics => None,
            },
            Screen::Task(view) => Some(view.id),
            Screen::Lease(view) => Some(view.task),
            Screen::Attempt(view) => Some(view.task),
            Screen::Change(_) | Screen::Import(_) | Screen::Help => None,
        }
    }

    /// The agent the operator's next action applies to: the selected one, or
    /// the holder of the selected lease.
    pub fn selected_agent(&self) -> Option<AgentId> {
        match self.screen() {
            Screen::Home(home) if home.pane == Pane::Agents => {
                let agents = self.agents();
                agents
                    .get(home.agents.index(agents.iter().map(|agent| agent.id)))
                    .map(|agent| agent.id)
            }
            Screen::Home(home) if home.pane == Pane::Runners => {
                let agents = self.agents();
                agents
                    .get(home.runners.index(agents.iter().map(|agent| agent.id)))
                    .map(|agent| agent.id)
            }
            Screen::Home(home) if home.pane == Pane::NeedsYou => {
                match self.selected_need(home)?.kind {
                    Kind::StuckLease { holder, .. } | Kind::Silent { holder, .. } => Some(holder),
                    _ => None,
                }
            }
            Screen::Lease(view) => self.lease_of(view.task).map(|lease| lease.holder_id),
            _ => None,
        }
    }

    /// The selected item of the needs-you list.
    pub fn selected_need(&self, home: &Home) -> Option<Item> {
        let needs = self.needs();
        let index = home.needs.index(needs.iter().map(Item::key));
        needs.into_iter().nth(index)
    }

    /// The selected change of the list of open changes.
    pub fn selected_change(&self, home: &Home) -> Option<&ChangeResponse> {
        if home.pane == Pane::Queues {
            let changes = self.queued_changes();
            return changes
                .get(home.queues.index(changes.iter().map(|change| change.id)))
                .copied();
        }
        let changes = self.store.open_changes(self.scope);
        changes.get(home.changes.index(changes.iter().map(|change| change.id)))
    }

    /// The open changes of the integration queues, repository by
    /// repository, as listed.
    pub fn queued_changes(&self) -> Vec<&ChangeResponse> {
        self.store
            .queues(self.scope)
            .iter()
            .flat_map(|queue| &queue.changes)
            .collect()
    }

    /// A repository's name, or its short ID until the repositories are read.
    pub fn repository_name(&self, id: RepositoryId) -> String {
        self.store
            .repositories()
            .iter()
            .find(|repository| repository.id == id)
            .map_or_else(
                || id.0.to_string()[..8].to_owned(),
                |repository| repository.name.clone(),
            )
    }

    /// The tasks of the dependency graph, in the order shown.
    pub fn graph_ids(&self) -> Vec<TaskId> {
        self.store
            .dependencies(self.scope)
            .map(|graph| {
                graph::nodes(graph)
                    .iter()
                    .map(|node| node.task.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The one task whose ID starts with `prefix`, among the loaded tasks
    /// and the graph's; says why when there is not exactly one.
    fn task_by_prefix(&mut self, prefix: &str) -> Option<TaskId> {
        let mut matches: Vec<TaskId> = self
            .loaded_tasks()
            .map(|pages| pages.tasks.as_slice())
            .unwrap_or_default()
            .iter()
            .chain(self.store.attention(self.scope))
            .map(|item| item.task.id)
            .chain(self.graph_ids())
            .filter(|id| !prefix.is_empty() && id.0.to_string().starts_with(prefix))
            .collect();
        matches.sort_by_key(|id| id.0);
        matches.dedup();
        match matches.as_slice() {
            [id] => return Some(*id),
            [] => self.say(&format!("no task starts with {prefix:?}"), true),
            _ => self.say(&format!("several tasks start with {prefix:?}"), true),
        }
        None
    }

    /// Whether the token may do what the operator may, such as read the
    /// reports: the operator token or an administrator's.
    pub fn is_operator(&self) -> bool {
        self.store.me().is_some_and(|me| me.principal.administers())
    }

    /// The repository a new task goes to: the one in scope, or the only one
    /// of the project in scope.
    pub fn target_repository(&self) -> Option<RepositoryId> {
        if let Some(repository) = self.scope.repository {
            return Some(repository);
        }
        let mut repositories = self.store.repositories().iter().filter(|repository| {
            self.scope
                .project
                .is_none_or(|project| repository.project_id == project)
        });
        match (repositories.next(), repositories.next()) {
            (Some(only), None) => Some(only.id),
            _ => None,
        }
    }

    /// The issue selected on an import screen.
    pub fn selected_issue(&self, view: &ImportView) -> Option<&TrackerIssue> {
        let issues = &self.store.issues(view.repository)?.issues;
        issues.get(
            view.issues
                .index(issues.iter().map(|issue| issue.external_id.clone())),
        )
    }

    /// Asks to make a task of the selected issue, on the head read with it.
    fn ask_import(&mut self) {
        let Screen::Import(view) = self.screen() else {
            return;
        };
        let repository_id = view.repository;
        let (Some(issue), Some(issues)) =
            (self.selected_issue(view), self.store.issues(repository_id))
        else {
            return;
        };
        let operation = Operation::CreateTask {
            repository_id,
            title: issue.title.clone(),
            description: Some(issue.description.clone()).filter(|body| !body.trim().is_empty()),
            priority: None,
            base_sha: issues.head.sha.clone(),
            issue: Some(IssueLink {
                connection_id: issues.head.connection_id,
                external_id: issue.external_id.clone(),
                url: issue.url.as_deref().and_then(|url| url.parse().ok()),
            }),
        };
        self.ask(operation);
    }

    /// The dead letter selected on the report.
    pub fn selected_dead_letter(&self) -> Option<Uuid> {
        match self.screen() {
            Screen::Home(home) if home.pane == Pane::DeadLetters => {
                self.selected_dead_letter_row(home).map(|dead| dead.id)
            }
            _ => None,
        }
    }

    fn selected_dead_letter_row(&self, home: &Home) -> Option<&DeadLetterResponse> {
        let dead_letters = self.store.dead_letters();
        dead_letters.get(
            home.dead_letters
                .index(dead_letters.iter().map(|dead| dead.id)),
        )
    }

    /// The open change the operator's next verdict applies to: the change
    /// shown, or the one selected among the open changes or needs.
    /// The task on screen, if its flow waits for a person to approve the
    /// next step.
    fn waiting_flow_task(&self) -> Option<TaskId> {
        let Screen::Task(view) = self.screen() else {
            return None;
        };
        let run = self.store.flow(view.id)?;
        (run.status == FlowRunStatus::WaitingApproval).then_some(view.id)
    }

    pub fn selected_open_change(&self) -> Option<ChangeId> {
        let id = match self.screen() {
            Screen::Change(view) => view.id,
            Screen::Home(home) => match home.pane {
                Pane::Changes | Pane::Queues => self.selected_change(home)?.id,
                Pane::NeedsYou => match self.selected_need(home)?.kind {
                    Kind::OpenChange { change_id, .. } => change_id,
                    _ => return None,
                },
                _ => return None,
            },
            _ => return None,
        };
        let status = self
            .store
            .integration(id)
            .map(|integration| integration.status.as_str())
            .or_else(|| {
                self.store
                    .open_changes(self.scope)
                    .iter()
                    .find(|change| change.id == id)
                    .map(|change| change.status.as_str())
            });
        // Unknown counts as open: the API is the judge.
        (!matches!(status, Some("integrated" | "stale" | "rejected"))).then_some(id)
    }

    /// The task change `id` was proposed for, if the console knows it.
    pub fn change_task(&self, id: ChangeId) -> Option<TaskId> {
        self.screens
            .iter()
            .find_map(|screen| match screen {
                Screen::Change(view) if view.id == id => Some(view.task),
                _ => None,
            })
            .or_else(|| {
                self.store
                    .open_changes(self.scope)
                    .iter()
                    .find(|change| change.id == id)
                    .map(|change| change.task_id)
            })
    }

    fn screen_change(&self) -> Option<&Screen> {
        Some(self.screen()).filter(|screen| matches!(screen, Screen::Change(_)))
    }

    /// The selected entry of the log.
    pub fn selected_entry(&self, home: &Home) -> Option<&ChangeLogEntry> {
        let log = self.store.log();
        log.get(home.log.index(log.iter().map(|entry| entry.id)))
    }

    /// The change a change screen shows, from its task's changes.
    pub fn change(&self, view: &ChangeView) -> Option<&ChangeResponse> {
        self.store
            .changes(view.task)
            .iter()
            .find(|change| change.id == view.id)
    }

    /// The entries of the task's history that touched one change, newest
    /// first.
    pub fn change_history(&self, view: &ChangeView) -> Vec<&ChangeLogEntry> {
        change_history(&self.store, view)
    }

    /// The reads the screens on the stack depend on.
    pub fn wanted(&self) -> HashSet<Query> {
        let list = self.task_list();
        let mut wanted: HashSet<Query> = [
            Query::Me,
            Query::Projects,
            Query::Repositories,
            Query::Attention(self.scope),
            Query::OpenChanges(self.scope),
            // Holders are shown by name everywhere.
            Query::Agents(self.scope),
        ]
        .into();
        match self.home().view {
            View::Log => {
                wanted.insert(Query::Log);
            }
            View::Report => wanted.extend([Query::Report, Query::DeadLetters]),
            View::Queues => {
                wanted.insert(Query::Queues(self.scope));
                // Each change shows how far its checks and approvals got.
                wanted.extend(
                    self.queued_changes()
                        .iter()
                        .map(|change| Query::Integration(change.id)),
                );
            }
            View::Graph => {
                wanted.insert(Query::Dependencies(self.scope));
            }
            // The whole catalog, whatever the scope, with each project's agents.
            View::Catalog => wanted.extend([Query::Catalog, Query::Agents(Scope::default())]),
            View::Connections => {
                wanted.insert(Query::Catalog);
            }
            View::Analytics => wanted.extend([Query::Analytics(self.scope), Query::Alerts]),
            View::Documents => {
                wanted.insert(Query::Documents(self.document_scope()));
                if let Some(repository) = self.scope.repository {
                    wanted.insert(Query::Limits(repository));
                }
            }
            View::Home | View::Tasks | View::Changes | View::Agents | View::Runners => {}
        }
        // The header shows the interventions trend.
        if self.is_operator() {
            wanted.insert(Query::Report);
        }
        // Keep the list shown until the one asked for answers.
        if self.store.task_list(&list).is_none()
            && let Some(shown) = &self.home().shown
        {
            wanted.insert(Query::Tasks(shown.clone()));
        }
        wanted.insert(Query::Tasks(list));
        for screen in &self.screens {
            match screen {
                Screen::Task(view) => wanted.extend([
                    Query::Task(view.id),
                    Query::Changes(view.id),
                    Query::History(view.id),
                    Query::Tags(view.id),
                    Query::Flow(view.id),
                ]),
                // A change is read from its task's changes and history.
                Screen::Change(view) => wanted.extend([
                    Query::Task(view.task),
                    Query::Changes(view.task),
                    Query::History(view.task),
                    Query::Integration(view.id),
                    Query::Diff(view.id),
                ]),
                Screen::Lease(view) => {
                    wanted.extend([
                        Query::Task(view.task),
                        Query::Changes(view.task),
                        Query::History(view.task),
                    ]);
                    if let Some(lease) = self.lease_of(view.task) {
                        wanted.insert(Query::AgentTokens(lease.holder_id));
                    }
                }
                Screen::Import(view) => {
                    wanted.insert(Query::Issues(view.repository));
                }
                Screen::Attempt(view) => {
                    wanted.insert(Query::Task(view.task));
                }
                Screen::Home(_) | Screen::Help => {}
            }
        }
        if let Some(Prompt::Input {
            purpose: Purpose::NewTask(repository),
            ..
        }) = &self.prompt
        {
            wanted.insert(Query::Head(*repository));
        }
        if let Some(Prompt::Confirm { operation, .. }) = &self.prompt {
            wanted.extend(preview_of(operation));
        }
        // A connection's owner is found in the catalog, from any view.
        if let Some(Prompt::Input {
            purpose: Purpose::Connect(..),
            ..
        }) = &self.prompt
        {
            wanted.insert(Query::Catalog);
        }
        wanted
    }

    fn refresh(&mut self) -> Vec<Effect> {
        let wanted = self.wanted();
        self.store
            .want(&wanted)
            .into_iter()
            .map(Effect::Fetch)
            .collect()
    }

    fn act(&mut self, action: Action) -> Vec<Effect> {
        if self.prompt.is_some() {
            return self.prompted(action);
        }
        match action {
            Action::Quit => self.quit = true,
            Action::Help => {
                if self.screen() != &Screen::Help {
                    self.screens.push(Screen::Help);
                }
            }
            Action::Back | Action::Cancel => {
                if self.screens.len() > 1 {
                    self.screens.pop();
                }
            }
            Action::Up => self.move_by(-1),
            Action::Down => self.move_by(1),
            Action::Top => self.move_by(isize::MIN),
            Action::Bottom => self.move_by(isize::MAX),
            Action::NextPane => match self.screens.last_mut() {
                Some(Screen::Home(home)) => {
                    let panes = Pane::of(home.view);
                    let at = panes.iter().position(|pane| *pane == home.pane);
                    home.pane = panes[at.map_or(0, |at| (at + 1) % panes.len())];
                }
                Some(Screen::Task(view)) => {
                    view.tab = match view.tab {
                        Tab::Changes => Tab::History,
                        Tab::History => Tab::Flow,
                        Tab::Flow => Tab::Changes,
                    };
                }
                Some(Screen::Change(view)) => {
                    view.focus = match view.focus {
                        ChangeFocus::Diff => ChangeFocus::History,
                        ChangeFocus::History => ChangeFocus::Diff,
                    };
                }
                _ => {}
            },
            Action::Open if matches!(self.screen(), Screen::Import(_)) => self.ask_import(),
            Action::Open if self.mode() == Mode::Catalog => self.scope_to_node(),
            Action::Open => {
                if let Some(screen) = self.opened() {
                    self.screens.push(screen);
                }
            }
            Action::Copy | Action::CopyCommit => {
                match self.copyable(action == Action::CopyCommit) {
                    Some(text) => {
                        self.say(&format!("copied {text}"), false);
                        return vec![Effect::Copy(text)];
                    }
                    None => self.say("nothing to copy here", true),
                }
            }
            Action::Refresh => self.store.invalidate_all(),
            Action::Filter => {
                self.prompt = Some(Prompt::Input {
                    purpose: Purpose::Filter,
                    text: self.home().filter.raw.clone(),
                });
            }
            Action::Palette => {
                self.prompt = Some(Prompt::Input {
                    purpose: Purpose::Command,
                    text: String::new(),
                });
            }
            Action::Show(view) => {
                self.screens.truncate(1);
                let home = self.home_mut();
                if home.view != view {
                    home.view = view;
                    home.pane = Pane::of(view)[0];
                }
            }
            Action::Release => self.ask_release(),
            Action::SendMessage => match self.screen() {
                Screen::Attempt(view) if self.live.epoch > 0 => {
                    let purpose = Purpose::Message(view.task, self.live.epoch);
                    if self.offered(capability::ATTEMPT_STEER) {
                        self.prompt = Some(Prompt::Input {
                            purpose,
                            text: String::new(),
                        });
                    }
                }
                _ => self.say("open an attempt that has output first", true),
            },
            Action::Drain => match self.selected_agent() {
                Some(agent_id) => self.ask(Operation::CommandAgent {
                    agent_id,
                    command: AgentCommand::Drain,
                }),
                None => self.say("select an agent first", true),
            },
            Action::Resume => match self.selected_agent() {
                Some(agent_id) => {
                    return self.run_now(Operation::CommandAgent {
                        agent_id,
                        command: AgentCommand::Resume,
                    });
                }
                None => self.say("select an agent first", true),
            },
            Action::Wait => self.wait(),
            Action::DisableAgent => match self.selected_agent() {
                Some(agent_id) => self.ask(Operation::DisableAgent { agent_id }),
                None => self.say("select an agent first", true),
            },
            Action::FullLog => {
                if let Some(task) = self.selected_task() {
                    let mut view = TaskView::new(task);
                    view.tab = Tab::History;
                    self.screens.push(Screen::Task(view));
                }
            }
            Action::Delete if matches!(self.home().view, View::Catalog | View::Connections) => {
                self.ask_delete();
            }
            Action::Delete => {
                if let Some(task_id) = self.selected_task() {
                    self.ask(Operation::DeleteTask { task_id });
                }
            }
            Action::NewChild => {
                if self.offered(capability::CATALOG_MANAGE) {
                    self.prompt = Some(Prompt::Input {
                        purpose: Purpose::NewChild(self.selected_node()),
                        text: String::new(),
                    });
                }
            }
            Action::Rename | Action::Edit | Action::Move => self.ask_catalog(action),
            Action::Connect | Action::ConnectInBrowser => {
                if self.offered(capability::CATALOG_MANAGE) {
                    let method = if action == Action::Connect {
                        Method::Device
                    } else {
                        Method::Browser
                    };
                    self.prompt = Some(Prompt::Input {
                        purpose: Purpose::Connect(method, self.connect_owner()),
                        text: connect::PROVIDER.to_owned(),
                    });
                }
            }
            Action::NewTask | Action::Import => {
                let Some(repository) = self.target_repository() else {
                    self.say("narrow to one repository first: :repo <name>", true);
                    return Vec::new();
                };
                if !self.offered(capability::TASK_CREATE) {
                    return Vec::new();
                }
                // The head moves: read it again for this task.
                if action == Action::NewTask {
                    self.store.invalidate([Query::Head(repository)]);
                    self.prompt = Some(Prompt::Input {
                        purpose: Purpose::NewTask(repository),
                        text: String::new(),
                    });
                } else {
                    self.store.invalidate([Query::Issues(repository)]);
                    self.screens
                        .push(Screen::Import(ImportView::new(repository)));
                }
            }
            Action::Requeue => {
                if let Some(delivery_id) = self.selected_dead_letter() {
                    self.ask(Operation::RetryDeadLetter { delivery_id });
                    return Vec::new();
                }
                let Some(task_id) = self.selected_task() else {
                    return Vec::new();
                };
                let status = self
                    .store
                    .task(task_id)
                    .map(|detail| detail.task.status.as_str())
                    .or_else(|| {
                        self.listed_task(task_id)
                            .map(|item| item.task.status.as_str())
                    });
                if matches!(status, Some("failed" | "blocked")) {
                    self.ask(Operation::RequeueTask {
                        task_id,
                        extra_attempts: 1,
                    });
                } else {
                    self.say("only a failed or blocked task can be requeued", true);
                }
            }
            Action::Approve
                if matches!(self.screen(), Screen::Task(_))
                    && self.waiting_flow_task().is_some() =>
            {
                if let Some(task_id) = self.waiting_flow_task() {
                    self.ask(Operation::ApproveFlowStep { task_id });
                }
            }
            Action::Approve | Action::Reject => {
                let Some(change) = self.selected_open_change() else {
                    self.say("select an open change first", true);
                    return Vec::new();
                };
                if !self.offered(capability::CHANGE_REVIEW) {
                    return Vec::new();
                }
                let purpose = if action == Action::Approve {
                    Purpose::Approve(change)
                } else {
                    Purpose::Reject(change)
                };
                self.prompt = Some(Prompt::Input {
                    purpose,
                    text: String::new(),
                });
            }
            Action::NextFile | Action::PreviousFile | Action::NextHunk | Action::PreviousHunk => {
                let Some(Screen::Change(view)) = self.screens.last() else {
                    return Vec::new();
                };
                let lines = self
                    .store
                    .diff(view.id)
                    .map(diff::lines)
                    .unwrap_or_default();
                let (kind, forward) = match action {
                    Action::NextFile => (LineKind::File, true),
                    Action::PreviousFile => (LineKind::File, false),
                    Action::NextHunk => (LineKind::Hunk, true),
                    _ => (LineKind::Hunk, false),
                };
                if let Some(Screen::Change(view)) = self.screens.last_mut() {
                    view.scroll = diff::jump(&lines, view.scroll, kind, forward);
                    view.focus = ChangeFocus::Diff;
                }
            }
            Action::WideDiff => {
                if let Some(Screen::Change(view)) = self.screens.last_mut() {
                    view.wide = !view.wide;
                    view.focus = ChangeFocus::Diff;
                }
            }
            Action::CopyCheckout => {
                let Some(Screen::Change(view)) = self.screen_change() else {
                    return Vec::new();
                };
                let Some(change) = self.change(view) else {
                    self.say("the change is still loading", true);
                    return Vec::new();
                };
                let text = format!(
                    "git fetch origin {} && git checkout --detach {}",
                    change.branch, change.result_sha
                );
                self.say("copied the checkout commands", false);
                return vec![Effect::Copy(text)];
            }
            Action::Tag | Action::Untag => {
                if let Some(task_id) = self.selected_task() {
                    if !self.offered(capability::TAG_WRITE) {
                        return Vec::new();
                    }
                    let purpose = if action == Action::Tag {
                        Purpose::SetTag(task_id)
                    } else {
                        Purpose::RemoveTag(task_id)
                    };
                    self.prompt = Some(Prompt::Input {
                        purpose,
                        text: String::new(),
                    });
                }
            }
            Action::Retry => {
                if let Some((operation, key)) = self.retry.take() {
                    return vec![self.run(operation, key)];
                }
                self.say("nothing to retry", false);
            }
            Action::Reconnect => {
                if matches!(self.stream, StreamStatus::Down(_)) {
                    self.stream = StreamStatus::Connecting;
                    return vec![Effect::Follow];
                }
            }
            Action::Input(_)
            | Action::Erase
            | Action::Submit
            | Action::Complete
            | Action::OpenPage => {}
        }
        Vec::new()
    }

    /// The catalog row selected, if the catalog shows, or the selected
    /// connection's.
    pub fn selected_node(&self) -> Option<Node> {
        let Screen::Home(home) = self.screen() else {
            return None;
        };
        match home.view {
            View::Catalog => {
                let rows = self.catalog_rows();
                let at = home.catalog.index(rows.iter().map(|row| row.node));
                rows.get(at).map(|row| row.node)
            }
            View::Connections => self
                .selected_connection()
                .map(|connection| Node::Connection(connection.id)),
            _ => None,
        }
    }

    /// The connection selected, if the connections show.
    pub fn selected_connection(&self) -> Option<&ConnectionResponse> {
        let Screen::Home(home) = self.screen() else {
            return None;
        };
        if home.view != View::Connections {
            return None;
        }
        let connections = self.store.catalog()?.connections_by_name();
        let at = home
            .connections
            .index(connections.iter().map(|connection| connection.id));
        connections.get(at).copied()
    }

    /// Whose a new connection is unless the operator names an owner: the
    /// selected row's, else the project in scope.
    fn connect_owner(&self) -> Option<Node> {
        self.selected_node()
            .or_else(|| self.scope.project.map(Node::Project))
    }

    /// The catalog's rows, as shown.
    pub fn catalog_rows(&self) -> Vec<catalog::Row> {
        self.store.catalog().map_or_else(Vec::new, |catalog| {
            catalog.rows(self.store.agents(Scope::default()))
        })
    }

    /// Narrows the console to the selected project or repository, and
    /// shows its tasks.
    fn scope_to_node(&mut self) {
        let scope = match self.selected_node() {
            Some(Node::Project(project)) => Scope {
                project: Some(project),
                repository: None,
            },
            Some(Node::Repository(id)) => {
                let project = self
                    .store
                    .catalog()
                    .and_then(|catalog| catalog.repository(id))
                    .map(|repository| repository.project_id);
                Scope {
                    project,
                    repository: Some(id),
                }
            }
            _ => return self.say("⏎ narrows the console to a project or repository", true),
        };
        self.set_scope(scope);
        let home = self.home_mut();
        home.view = View::Tasks;
        home.pane = Pane::Tasks;
    }

    /// Opens the prompt that renames, edits, or moves the selected row.
    fn ask_catalog(&mut self, action: Action) {
        let (Some(node), Some(catalog)) = (self.selected_node(), self.store.catalog()) else {
            return self.say("select a row of the catalog first: 9", true);
        };
        let text = match action {
            Action::Rename if matches!(node, Node::Agents(_)) => {
                return self.say("this row has no name of its own", true);
            }
            Action::Rename => catalog.name(node).unwrap_or_default().to_owned(),
            Action::Edit => match node {
                Node::Project(id) => match catalog.project(id) {
                    Some(project) => format!("lease={}", project.max_lease_seconds),
                    None => return,
                },
                Node::Repository(id) => match catalog.repository(id) {
                    Some(repository) => format!(
                        "remote={} ref={} approvals={} merge={}",
                        repository.git_remote_url,
                        catalog::branch(&repository.default_ref),
                        repository.required_approvals,
                        repository.merge_method
                    ),
                    None => return,
                },
                _ => {
                    return self.say(
                        "only projects and repositories have settings; r renames",
                        true,
                    );
                }
            },
            _ if matches!(
                node,
                Node::Group(_) | Node::Project(_) | Node::Repository(_)
            ) =>
            {
                String::new()
            }
            _ => return self.say("only groups, projects, and repositories move", true),
        };
        if !self.offered(capability::CATALOG_MANAGE) {
            return;
        }
        let purpose = match action {
            Action::Rename => Purpose::Rename(node),
            Action::Edit => Purpose::Edit(node),
            _ => Purpose::Move(node),
        };
        self.prompt = Some(Prompt::Input { purpose, text });
    }

    /// Asks to delete the selected row, previewing what it owns.
    fn ask_delete(&mut self) {
        let Some(node) = self.selected_node() else {
            return self.say("select a row of the catalog first", true);
        };
        let Some((resource, id)) = node.resource() else {
            return self.say("agents are disabled, not deleted: 4 lists them", true);
        };
        let name = self
            .store
            .catalog()
            .and_then(|catalog| catalog.name(node))
            .unwrap_or_default()
            .to_owned();
        self.ask(Operation::Delete {
            resource,
            id,
            name,
            force: false,
        });
    }

    /// `operation` as it would run now: a move or delete detaches what its
    /// preview shows, and refuses while the preview is unread or blocked.
    pub fn resolved(&self, operation: &Operation) -> Result<Operation, String> {
        let mut operation = operation.clone();
        match &mut operation {
            Operation::MoveProject {
                project_id,
                owner,
                force,
            } => {
                let planned = PlannedMove::Project(*project_id, owner.clone());
                *force = detaches(self.store.move_preview(&planned))?;
            }
            Operation::MoveRepository {
                repository_id,
                project_id,
                force,
            } => {
                let planned = PlannedMove::Repository(*repository_id, *project_id);
                *force = detaches(self.store.move_preview(&planned))?;
            }
            Operation::Delete {
                resource,
                id,
                force,
                ..
            } => {
                let tree = self
                    .store
                    .tree(*resource, *id)
                    .ok_or("still reading what it owns")?;
                *force = !tree.children.is_empty();
            }
            _ => {}
        }
        Ok(operation)
    }

    fn prompted(&mut self, action: Action) -> Vec<Effect> {
        if matches!(self.prompt, Some(Prompt::Authorize(_))) {
            return self.authorizing(action);
        }
        if action == Action::Complete {
            self.complete_command();
            return Vec::new();
        }
        let Some(prompt) = self.prompt.as_mut() else {
            return Vec::new();
        };
        match (prompt, action) {
            (_, Action::Cancel) => self.prompt = None,
            (Prompt::Confirm { typed, .. } | Prompt::Input { text: typed, .. }, Action::Erase) => {
                typed.pop();
            }
            (Prompt::Confirm { operation, .. }, Action::Input('y'))
                if operation.spec().danger != Danger::Destructive =>
            {
                return self.confirmed();
            }
            // Waiting is the release dialog's other answer.
            (Prompt::Confirm { operation, .. }, Action::Input('w'))
                if matches!(**operation, Operation::ReleaseTask { .. }) =>
            {
                self.prompt = None;
                self.wait();
            }
            (
                Prompt::Confirm { typed, .. } | Prompt::Input { text: typed, .. },
                Action::Input(c),
            ) => {
                typed.push(c);
            }
            (
                Prompt::Confirm {
                    operation, typed, ..
                },
                Action::Submit,
            ) => {
                if operation.spec().danger != Danger::Destructive
                    || typed == confirm_word(operation)
                {
                    return self.confirmed();
                }
            }
            (Prompt::Input { purpose, text }, Action::Submit) => {
                let (purpose, text) = (*purpose, text.trim().to_owned());
                self.prompt = None;
                return self.submitted(purpose, &text);
            }
            _ => {}
        }
        Vec::new()
    }

    /// Completes the command line as far as the names it could be agree,
    /// and lists them when they disagree.
    fn complete_command(&mut self) {
        let Some(Prompt::Input {
            purpose: Purpose::Command,
            text,
        }) = &self.prompt
        else {
            return;
        };
        let views: Vec<String> = View::ALL
            .iter()
            .map(|view| view.name().to_lowercase())
            .collect();
        let projects: Vec<&str> = self
            .store
            .projects()
            .iter()
            .map(|project| project.name.as_str())
            .collect();
        let repositories: Vec<&str> = self
            .store
            .repositories()
            .iter()
            .filter(|repository| {
                self.scope
                    .project
                    .is_none_or(|project| repository.project_id == project)
            })
            .map(|repository| repository.name.as_str())
            .collect();
        let (completed, open) = palette::complete(
            text,
            palette::COMMANDS
                .into_iter()
                .chain(views.iter().map(String::as_str)),
            &projects,
            &repositories,
        );
        if !open.is_empty() {
            self.say(&open.join(" · "), false);
        }
        if let Some(Prompt::Input { text, .. }) = &mut self.prompt {
            *text = completed;
        }
    }

    fn confirmed(&mut self) -> Vec<Effect> {
        let Some(Prompt::Confirm { operation, key, .. }) = &self.prompt else {
            return Vec::new();
        };
        match self.resolved(operation) {
            Ok(operation) => {
                let key = key.clone();
                self.prompt = None;
                vec![self.run(operation, key)]
            }
            Err(reason) => {
                self.say(&reason, true);
                Vec::new()
            }
        }
    }

    fn submitted(&mut self, purpose: Purpose, text: &str) -> Vec<Effect> {
        match purpose {
            Purpose::Filter => match Filter::parse(text) {
                Ok(filter) => {
                    let home = self.home_mut();
                    // A new status or tag is a new list, read from its start.
                    if (&filter.status, &filter.tag) != (&home.filter.status, &home.filter.tag) {
                        home.more_pages = 0;
                    }
                    // The selection stays on its task if the filter keeps it.
                    home.filter = filter;
                    home.pane = Pane::Tasks;
                }
                Err(error) => self.say(&error, true),
            },
            Purpose::SetTag(task_id) => match TagSelector::parse(text) {
                Ok(tag) => {
                    let operation = Operation::SetTag {
                        resource: ResourceKind::Task,
                        id: task_id.0,
                        key: tag.key.as_str().to_owned(),
                        value: tag.value.unwrap_or_default(),
                    };
                    let key = operation.new_key(SURFACE);
                    return vec![self.run(operation, key)];
                }
                Err(error) => self.say(&format!("not a tag: {error}"), true),
            },
            Purpose::RemoveTag(task_id) => match TagKey::new(text.to_owned()) {
                Ok(tag) => {
                    let operation = Operation::RemoveTag {
                        resource: ResourceKind::Task,
                        id: task_id.0,
                        key: tag.as_str().to_owned(),
                    };
                    let key = operation.new_key(SURFACE);
                    return vec![self.run(operation, key)];
                }
                Err(error) => self.say(&format!("not a tag key: {error}"), true),
            },
            Purpose::Command => return self.command(text),
            Purpose::Message(task_id, lease_epoch) => {
                if !text.trim().is_empty() {
                    return self.run_now(Operation::SendMessage {
                        task_id,
                        lease_epoch,
                        body: text.to_owned(),
                    });
                }
            }
            Purpose::NewTask(repository_id) => {
                let title = text.trim();
                if title.is_empty() {
                    self.say("a task needs a title", true);
                    return Vec::new();
                }
                match self.store.head(repository_id) {
                    Some(head) => {
                        let base_sha = head.sha.clone();
                        self.ask(Operation::CreateTask {
                            repository_id,
                            title: title.to_owned(),
                            description: None,
                            priority: None,
                            base_sha,
                            issue: None,
                        });
                    }
                    None => match self.store.error(&Query::Head(repository_id)) {
                        Some(error) => {
                            let error = format!("cannot read where the repository stands: {error}");
                            self.say(&error, true);
                        }
                        None => {
                            self.say("still reading where the repository stands", true);
                            self.prompt = Some(Prompt::Input {
                                purpose,
                                text: text.to_owned(),
                            });
                        }
                    },
                }
            }
            Purpose::NewChild(parent) => match new_resource(parent, text, self.store.catalog()) {
                Ok(resource) => return self.run_now(Operation::Create(resource)),
                Err(error) => self.say(&error, true),
            },
            Purpose::Rename(node) => {
                let Some((resource, id)) = node.resource() else {
                    return Vec::new();
                };
                match validate_name(text) {
                    Ok(()) => {
                        return self.run_now(Operation::Rename {
                            resource,
                            id,
                            name: text.to_owned(),
                        });
                    }
                    Err(error) => self.say(&error.to_string(), true),
                }
            }
            Purpose::Edit(node) => match self.edit(node, text) {
                Ok(Some(operation)) => self.ask(operation),
                Ok(None) => self.say("nothing changed", false),
                Err(error) => self.say(&error, true),
            },
            Purpose::Move(node) => {
                let destination = match self.store.catalog() {
                    Some(catalog) => catalog.destination(node, text),
                    None => Err("the catalog is still loading".to_owned()),
                };
                match (node, destination) {
                    (_, Err(error)) => self.say(&error, true),
                    (Node::Group(group_id), Ok(Destination::Group(parent_group_id))) => {
                        self.ask(Operation::MoveGroup {
                            group_id,
                            parent_group_id,
                        });
                    }
                    (Node::Project(project_id), Ok(Destination::Owner(owner))) => {
                        self.ask(Operation::MoveProject {
                            project_id,
                            owner,
                            force: false,
                        });
                    }
                    (Node::Repository(repository_id), Ok(Destination::Project(project_id))) => {
                        self.ask(Operation::MoveRepository {
                            repository_id,
                            project_id,
                            force: false,
                        });
                    }
                    _ => {}
                }
            }
            Purpose::Connect(method, owner) => {
                let parsed = match self.store.catalog() {
                    Some(catalog) => connect::parse(text, owner, catalog),
                    None => Err("the catalog is still loading".to_owned()),
                };
                match parsed {
                    Ok((name, owner)) => {
                        return self.authorize(Authorization::new(method, owner, name));
                    }
                    Err(error) => self.say(&error, true),
                }
            }
            Purpose::Approve(change_id) | Purpose::Reject(change_id) => {
                let note = (!text.is_empty()).then(|| text.to_owned());
                self.ask(if matches!(purpose, Purpose::Approve(_)) {
                    Operation::ApproveChange { change_id, note }
                } else {
                    Operation::RejectChange { change_id, note }
                });
            }
        }
        Vec::new()
    }

    /// Runs a palette command: the same intents as the keys, by name.
    fn command(&mut self, text: &str) -> Vec<Effect> {
        let (name, argument) = text.split_once(' ').unwrap_or((text, ""));
        let argument = argument.trim();
        let action = match name {
            "" => return Vec::new(),
            "q" | "quit" => Action::Quit,
            "help" => Action::Help,
            "refresh" => Action::Refresh,
            "release" => Action::Release,
            "delete" => Action::Delete,
            "wait" => Action::Wait,
            "disable" => Action::DisableAgent,
            "send" => Action::SendMessage,
            "drain" => Action::Drain,
            "resume" => Action::Resume,
            "approve" => Action::Approve,
            "requeue" => Action::Requeue,
            "new" => Action::NewTask,
            "import" => Action::Import,
            "reject" => Action::Reject,
            "log" if argument == "task" => Action::FullLog,
            "retry" => Action::Retry,
            "reconnect" => Action::Reconnect,
            "connect" | "connect-browser" => {
                let action = if name == "connect" {
                    Action::Connect
                } else {
                    Action::ConnectInBrowser
                };
                if argument.is_empty() {
                    return self.act(action);
                }
                if !self.offered(capability::CATALOG_MANAGE) {
                    return Vec::new();
                }
                let method = if name == "connect" {
                    Method::Device
                } else {
                    Method::Browser
                };
                return self.submitted(Purpose::Connect(method, self.connect_owner()), argument);
            }
            "filter" => {
                return self.submitted(Purpose::Filter, argument);
            }
            "tag" | "untag" => {
                let Some(task_id) = self.selected_task() else {
                    self.say("select a task first", true);
                    return Vec::new();
                };
                let purpose = if name == "tag" {
                    Purpose::SetTag(task_id)
                } else {
                    Purpose::RemoveTag(task_id)
                };
                return self.submitted(purpose, argument);
            }
            "project" => {
                self.scope_to_project(argument);
                return Vec::new();
            }
            "repo" | "repository" => {
                self.scope_to_repository(argument);
                return Vec::new();
            }
            "all" => {
                self.set_scope(Scope::default());
                return Vec::new();
            }
            "task" | "open" => {
                if let Some(id) = self.task_by_prefix(argument) {
                    self.open(id);
                }
                return Vec::new();
            }
            "grant" | "revoke" | "answer" | "delegation" => {
                return match access_operation(name, argument) {
                    Ok(operation) => {
                        self.ask(operation);
                        Vec::new()
                    }
                    Err(usage) => {
                        self.say(&usage, true);
                        Vec::new()
                    }
                };
            }
            "depend" | "undepend" => {
                let Some(task_id) = self.selected_task() else {
                    self.say("select the task that waits first", true);
                    return Vec::new();
                };
                let Some(depends_on) = self.task_by_prefix(argument) else {
                    return Vec::new();
                };
                let operation = if name == "depend" {
                    Operation::AddDependency {
                        task_id,
                        depends_on,
                    }
                } else {
                    Operation::RemoveDependency {
                        task_id,
                        depends_on,
                    }
                };
                if !self.offered(operation.spec().capability) {
                    return Vec::new();
                }
                let key = operation.new_key(SURFACE);
                return vec![self.run(operation, key)];
            }
            other => match View::ALL
                .into_iter()
                .find(|view| view.name().eq_ignore_ascii_case(other))
            {
                Some(view) => Action::Show(view),
                None => {
                    self.say(&format!("unknown command {other:?}; see ? for help"), true);
                    return Vec::new();
                }
            },
        };
        self.act(action)
    }

    /// The screen `Open` leads to from the current one.
    fn opened(&self) -> Option<Screen> {
        match self.screen() {
            Screen::Home(home) => match home.pane {
                Pane::NeedsYou => {
                    let item = self.selected_need(home)?;
                    Some(match item.kind {
                        Kind::StuckLease { .. } | Kind::Silent { .. } => {
                            Screen::Lease(LeaseView::new(item.task_id))
                        }
                        Kind::OpenChange { change_id, .. } => {
                            Screen::Change(ChangeView::new(change_id, item.task_id))
                        }
                        Kind::Failed | Kind::Blocked => Screen::Task(TaskView::new(item.task_id)),
                    })
                }
                Pane::Agents => self
                    .selected_task()
                    .map(|id| Screen::Lease(LeaseView::new(id))),
                Pane::Runners => self
                    .selected_task()
                    .map(|task| Screen::Attempt(AttemptView { task, back: 0 })),
                Pane::Changes | Pane::Queues => {
                    let change = self.selected_change(home)?;
                    Some(Screen::Change(ChangeView::new(change.id, change.task_id)))
                }
                Pane::Log => {
                    // An entry is filed under its task, among other resources.
                    let entry = self.selected_entry(home)?;
                    entry
                        .resources
                        .iter()
                        .map(|id| TaskId(*id))
                        .find(|id| self.listed_task(*id).is_some())
                        .map(|id| Screen::Task(TaskView::new(id)))
                }
                Pane::Tasks | Pane::Graph => self
                    .selected_task()
                    .map(|id| Screen::Task(TaskView::new(id))),
                // The catalog scopes instead; see `Action::Open`.
                Pane::Catalog | Pane::Connections | Pane::Documents | Pane::Analytics => None,
                // A dead letter about a change opens the change, if known.
                Pane::DeadLetters => {
                    let dead = self.selected_dead_letter_row(home)?;
                    let change = ChangeId(dead.aggregate_id);
                    if dead.aggregate_type != "change" {
                        return None;
                    }
                    let task = self.change_task(change)?;
                    Some(Screen::Change(ChangeView::new(change, task)))
                }
            },
            Screen::Task(view) if view.tab == Tab::Changes => {
                let changes = self.store.changes(view.id);
                let change =
                    changes.get(view.changes.index(changes.iter().map(|change| change.id)))?;
                Some(Screen::Change(ChangeView::new(change.id, view.id)))
            }
            Screen::Task(_)
            | Screen::Change(_)
            | Screen::Lease(_)
            | Screen::Attempt(_)
            | Screen::Import(_)
            | Screen::Help => None,
        }
    }

    /// What `Copy` (an ID) or `CopyCommit` (a commit) copies here: the
    /// selected task's, or the change's on a change screen.
    fn copyable(&self, commit: bool) -> Option<String> {
        match self.screen() {
            Screen::Home(home) if home.pane == Pane::Connections => self
                .selected_connection()
                .filter(|_| !commit)
                .map(|connection| connection.id.0.to_string()),
            Screen::Home(_) | Screen::Task(_) | Screen::Lease(_) | Screen::Attempt(_) => {
                let id = self.selected_task()?;
                if !commit {
                    return Some(id.0.to_string());
                }
                self.store
                    .task(id)
                    .map(|detail| &detail.task)
                    .or_else(|| self.listed_task(id).map(|item| &item.task))
                    .map(|task| task.base_sha.clone())
            }
            Screen::Change(view) => {
                if commit {
                    self.change(view).map(|change| change.result_sha.clone())
                } else {
                    Some(view.id.0.to_string())
                }
            }
            Screen::Import(view) => self
                .selected_issue(view)
                .map(|issue| issue.external_id.clone()),
            Screen::Help => None,
        }
    }

    /// Shows one project, by name or ID prefix; no name shows everything.
    fn scope_to_project(&mut self, wanted: &str) {
        if wanted.is_empty() {
            return self.set_scope(Scope::default());
        }
        let projects = self.store.projects();
        match find(projects, wanted, |project| (&project.name, project.id.0)) {
            Ok(project) => {
                let scope = Scope {
                    project: Some(project.id),
                    repository: None,
                };
                self.set_scope(scope);
            }
            Err(error) => self.say(&format!("{error} project"), true),
        }
    }

    /// Shows one repository, by name or ID prefix; no name widens the scope
    /// to the repository's project.
    fn scope_to_repository(&mut self, wanted: &str) {
        if wanted.is_empty() {
            let scope = Scope {
                repository: None,
                ..self.scope
            };
            return self.set_scope(scope);
        }
        let in_project: Vec<_> = self
            .store
            .repositories()
            .iter()
            .filter(|repository| {
                self.scope
                    .project
                    .is_none_or(|project| repository.project_id == project)
            })
            .collect();
        let found = find(&in_project, wanted, |repository| {
            (&repository.name, repository.id.0)
        })
        .map(|repository| Scope {
            project: Some(repository.project_id),
            repository: Some(repository.id),
        });
        match found {
            Ok(scope) => self.set_scope(scope),
            Err(error) => self.say(&format!("{error} repository"), true),
        }
    }

    fn set_scope(&mut self, scope: Scope) {
        if scope == self.scope {
            return;
        }
        self.scope = scope;
        let home = self.home_mut();
        home.more_pages = 0;
        // Another scope's tasks would mislead while this one loads.
        home.shown = None;
        let label = self
            .scope_label()
            .unwrap_or_else(|| "everything".to_owned());
        self.say(&format!("showing {label}"), false);
    }

    fn ask_release(&mut self) {
        let Some(task_id) = self.selected_task() else {
            return;
        };
        let lease = self
            .store
            .task(task_id)
            .and_then(|task| {
                task.lease
                    .as_ref()
                    .map(|lease| (task.task.status.clone(), lease.epoch))
            })
            .or_else(|| {
                let item = self.listed_task(task_id)?;
                item.lease
                    .as_ref()
                    .map(|lease| (item.task.status.clone(), lease.epoch))
            });
        match lease {
            Some((status, lease_epoch)) if status == "claimed" || status == "running" => {
                self.ask(Operation::ReleaseTask {
                    task_id,
                    lease_epoch,
                });
            }
            _ => self.say("this task holds no lease to release", true),
        }
    }

    /// Leaves the selected silent lease to lapse: it stops needing the
    /// operator until it does, and then needs them again if nobody claimed
    /// the task.
    fn wait(&mut self) {
        let Some(task) = self.selected_task() else {
            return;
        };
        let lease = self
            .lease_of(task)
            .filter(|lease| lease.expires_at > self.now)
            .map(|lease| (lease.epoch, lease.expires_at));
        let Some((epoch, lapses_at)) = lease else {
            return self.say("this task holds no live lease to wait for", true);
        };
        if !self.waiting.contains(&(task, epoch)) {
            self.waiting.push((task, epoch));
        }
        if matches!(self.screen(), Screen::Lease(_)) {
            self.screens.pop();
        }
        let at = lapses_at.with_timezone(&chrono::Local).format("%H:%M:%S");
        self.say(
            &format!("waiting: the lease lapses at {at}, then any agent may claim it"),
            false,
        );
    }

    /// Asks the operator to confirm `operation`, if the API offers it.
    fn ask(&mut self, operation: Operation) {
        if !self.offered(operation.spec().capability) {
            return;
        }
        let key = operation.new_key(SURFACE);
        self.prompt = Some(Prompt::Confirm {
            operation: Box::new(operation),
            key,
            typed: String::new(),
        });
    }

    fn offered(&mut self, capability: &str) -> bool {
        let offered = self.can(capability);
        if !offered {
            self.say("this API does not offer that to your token", true);
        }
        offered
    }

    /// Runs a safe `operation` at once, if the API offers it.
    fn run_now(&mut self, operation: Operation) -> Vec<Effect> {
        if !self.offered(operation.spec().capability) {
            return Vec::new();
        }
        let key = operation.new_key(SURFACE);
        vec![self.run(operation, key)]
    }

    /// The edit `text` asks of a project's or repository's settings, written
    /// `key=value`: `lease` for a project; `remote`, `ref`, `approvals`, and
    /// `merge` for a repository. `None` when it changes nothing.
    fn edit(&self, node: Node, text: &str) -> Result<Option<Operation>, String> {
        let catalog = self.store.catalog().ok_or("the catalog is still loading")?;
        let mut pairs = Vec::new();
        for word in text.split_whitespace() {
            let (key, value) = word
                .split_once('=')
                .ok_or_else(|| format!("{word:?} is not key=value"))?;
            pairs.push((key, value));
        }
        match node {
            Node::Project(project_id) => {
                let project = catalog.project(project_id).ok_or("the project is gone")?;
                let mut lease = project.max_lease_seconds;
                for (key, value) in pairs {
                    match key {
                        "lease" => {
                            lease = value
                                .trim_end_matches('s')
                                .parse()
                                .map_err(|_| format!("lease is in seconds, not {value:?}"))?;
                        }
                        other => {
                            return Err(format!("a project has no {other:?}; lease=<seconds>"));
                        }
                    }
                }
                validate_max_lease_seconds(lease).map_err(|error| error.to_string())?;
                Ok(
                    (lease != project.max_lease_seconds).then_some(Operation::EditProject {
                        project_id,
                        max_lease_seconds: lease,
                    }),
                )
            }
            Node::Repository(repository_id) => {
                let repository = catalog
                    .repository(repository_id)
                    .ok_or("the repository is gone")?;
                let (mut remote, mut git_ref, mut approvals, mut merge) = (None, None, None, None);
                for (key, value) in pairs {
                    match key {
                        "remote" => {
                            let url: url::Url = value
                                .parse()
                                .map_err(|_| format!("{value:?} is not a URL"))?;
                            remote = (url != repository.git_remote_url).then_some(url);
                        }
                        "ref" => {
                            git_ref = (catalog::branch(value)
                                != catalog::branch(&repository.default_ref))
                            .then(|| value.to_owned());
                        }
                        "approvals" => {
                            let wanted: u32 = value
                                .parse()
                                .map_err(|_| format!("approvals is a count, not {value:?}"))?;
                            approvals = (wanted != repository.required_approvals).then_some(wanted);
                        }
                        "merge" => {
                            merge = (value != repository.merge_method).then(|| value.to_owned());
                        }
                        other => {
                            return Err(format!(
                                "a repository has no {other:?}; remote, ref, approvals, merge"
                            ));
                        }
                    }
                }
                let request = magentos_contracts::UpdateRepositoryRequest {
                    git_remote_url: remote.clone(),
                    default_ref: git_ref.clone(),
                    required_approvals: approvals,
                    merge_method: merge.clone(),
                    ..Default::default()
                };
                if remote.is_none() && git_ref.is_none() && approvals.is_none() && merge.is_none() {
                    return Ok(None);
                }
                magentos_contracts::validate_update_repository(&request)
                    .map_err(|error| error.to_string())?;
                Ok(Some(Operation::EditRepository {
                    repository_id,
                    git_remote_url: remote,
                    default_ref: git_ref,
                    required_approvals: approvals,
                    merge_method: merge,
                }))
            }
            _ => Err("only projects and repositories have settings".to_owned()),
        }
    }

    fn run(&mut self, operation: Operation, key: String) -> Effect {
        self.say(&format!("{}…", operation.spec().title), false);
        self.running.push((operation.clone(), key.clone()));
        Effect::Run { operation, key }
    }

    fn ran(
        &mut self,
        operation: Operation,
        key: &str,
        result: Result<Value, ApiError>,
    ) -> Vec<Effect> {
        self.running.retain(|(_, running)| running != key);
        let task = match &operation {
            Operation::ReleaseTask { task_id, .. } | Operation::DeleteTask { task_id } => {
                Some(*task_id)
            }
            Operation::SetTag { id, .. } | Operation::RemoveTag { id, .. } => Some(TaskId(*id)),
            Operation::StartFlow { task_id, .. }
            | Operation::ApproveFlowStep { task_id }
            | Operation::SplitTask { task_id, .. }
            | Operation::AnswerSplitProposal { task_id, .. } => Some(*task_id),
            Operation::DisableAgent { .. }
            | Operation::CommandAgent { .. }
            | Operation::SetSecret { .. }
            | Operation::GrantAccess { .. }
            | Operation::RevokeGrant { .. }
            | Operation::AnswerRequest { .. }
            | Operation::SetDelegation { .. }
            | Operation::SetKitSettings { .. }
            | Operation::DeleteSecret { .. }
            | Operation::SetVariable { .. }
            | Operation::DeleteVariable { .. }
            | Operation::PutEnvironment { .. }
            | Operation::RollbackEnvironment { .. }
            | Operation::SaveDocument { .. }
            | Operation::RollbackDocument { .. }
            | Operation::SetDocumentStatus { .. }
            | Operation::AnswerDocumentProposal { .. }
            | Operation::MaterializeFeature { .. }
            | Operation::AnswerFeatureDecision { .. }
            | Operation::ApproveEnvironmentChange { .. }
            | Operation::RejectEnvironmentChange { .. }
            | Operation::TrustRunnerHost { .. }
            | Operation::CreateSyncLink { .. }
            | Operation::DeleteSyncLink { .. }
            | Operation::RunSyncLink { .. }
            | Operation::DeleteEnvironment { .. } => None,
            Operation::RequeueTask { task_id, .. }
            | Operation::EditTask { task_id, .. }
            | Operation::ControlAttempt { task_id, .. }
            | Operation::SendMessage { task_id, .. } => Some(*task_id),
            Operation::RetryDeadLetter { .. }
            | Operation::CreateTask { .. }
            | Operation::AddGroupMember { .. }
            | Operation::RemoveGroupMember { .. }
            | Operation::DisableAccount { .. }
            | Operation::DefineRole(_)
            | Operation::EditRole { .. }
            | Operation::DeleteRole { .. }
            | Operation::GiveRole(_)
            | Operation::TakeBackRole { .. }
            | Operation::ApproveInstruction { .. }
            | Operation::DeleteInstruction { .. }
            | Operation::AssignInstruction { .. }
            | Operation::UnassignInstruction { .. } => None,
            Operation::AddDependency { task_id, .. }
            | Operation::RemoveDependency { task_id, .. } => {
                self.store
                    .invalidate_where(|query| matches!(query, Query::Dependencies(_)));
                Some(*task_id)
            }
            Operation::ApproveChange { change_id, .. }
            | Operation::RejectChange { change_id, .. } => {
                self.store.invalidate([Query::Integration(*change_id)]);
                self.change_task(*change_id)
            }
            Operation::Create(_)
            | Operation::Rename { .. }
            | Operation::EditProject { .. }
            | Operation::EditRepository { .. }
            | Operation::MoveGroup { .. }
            | Operation::MoveProject { .. }
            | Operation::MoveRepository { .. }
            | Operation::Delete { .. } => {
                self.store.invalidate_where(|query| {
                    matches!(
                        query,
                        Query::Catalog
                            | Query::Projects
                            | Query::Repositories
                            | Query::MovePreview(_)
                            | Query::Tree(..)
                    )
                });
                None
            }
        };
        match result {
            Ok(_) => {
                self.say(&format!("{}: done", operation.spec().title), false);
                if let Operation::DeleteTask { task_id } = operation {
                    self.screens.retain(|screen| match screen {
                        Screen::Task(view) => view.id != task_id,
                        Screen::Change(view) => view.task != task_id,
                        Screen::Lease(view) => view.task != task_id,
                        Screen::Attempt(view) => view.task != task_id,
                        Screen::Home(_) | Screen::Import(_) | Screen::Help => true,
                    });
                }
            }
            Err(error) => {
                let hint = if error.retryable { "; R retries" } else { "" };
                self.say(
                    &format!("{}: {}{hint}", operation.spec().title, error),
                    true,
                );
                if error.retryable {
                    self.retry = Some((operation, key.to_owned()));
                }
            }
        }
        // The stream reports the change too; reading now shows it sooner.
        self.store.invalidate_where(|query| {
            matches!(
                query,
                Query::Tasks(_)
                    | Query::Attention(_)
                    | Query::OpenChanges(_)
                    | Query::Queues(_)
                    | Query::Dependencies(_)
                    | Query::Agents(_)
                    | Query::AgentTokens(_)
                    | Query::Report
                    | Query::DeadLetters
            )
        });
        if let Some(task) = task {
            self.store.invalidate([
                Query::Task(task),
                Query::Changes(task),
                Query::History(task),
                Query::Tags(task),
                Query::Flow(task),
            ]);
        }
        Vec::new()
    }

    fn streamed(&mut self, event: StreamEvent) -> Vec<Effect> {
        match event {
            StreamEvent::Connected => {
                // Every later commit will arrive, so read what is shown now.
                self.stream = StreamStatus::Live;
                self.store.invalidate_all();
            }
            StreamEvent::Commit(commit) => {
                let affected = sync::affected(&commit);
                self.store.invalidate_where(|query| affected.touches(query));
            }
            StreamEvent::Unreadable => self.store.invalidate_all(),
            StreamEvent::Lost(reason) | StreamEvent::Retrying(reason) => {
                self.stream = StreamStatus::Reconnecting(reason);
            }
            StreamEvent::Ended(error) => {
                self.say(
                    &format!("live updates stopped: {error}; ctrl-r reconnects"),
                    true,
                );
                self.stream = StreamStatus::Down(error.to_string());
            }
        }
        Vec::new()
    }

    fn open(&mut self, id: TaskId) {
        self.screens.push(Screen::Task(TaskView::new(id)));
    }

    fn move_by(&mut self, delta: isize) {
        let keys = self.home_keys();
        let (needs, tasks) = (&keys.needs, &keys.tasks);
        let store = &self.store;
        let more = self.loaded_tasks().is_some_and(|pages| pages.more);
        match self.screens.last_mut() {
            Some(Screen::Home(home)) => match home.pane {
                Pane::NeedsYou => home.needs.move_by(delta, needs),
                Pane::Agents => home.agents.move_by(delta, &keys.agents),
                Pane::Runners => home.runners.move_by(delta, &keys.agents),
                Pane::Changes => home.changes.move_by(delta, &keys.changes),
                Pane::Queues => home.queues.move_by(delta, &keys.queues),
                Pane::Graph => home.graph.move_by(delta, &keys.graph),
                Pane::Log => home.log.move_by(delta, &keys.log),
                Pane::DeadLetters => home.dead_letters.move_by(delta, &keys.dead_letters),
                Pane::Catalog => home.catalog.move_by(delta, &keys.catalog),
                Pane::Connections => home.connections.move_by(delta, &keys.connections),
                Pane::Documents => home.documents.move_by(delta, &keys.documents),
                // Nothing to select: the rules are few, the table is short.
                Pane::Analytics => {}
                Pane::Tasks => {
                    home.tasks.move_by(delta, tasks);
                    // Reaching the end of the loaded tasks loads the next page.
                    let at_end = home.tasks.index(tasks.iter().copied()) + 1 >= tasks.len();
                    if delta > 0 && at_end && more && 1 + home.more_pages < MAX_TASK_PAGES {
                        home.more_pages += 1;
                    }
                }
            },
            Some(Screen::Task(view)) => match view.tab {
                Tab::Changes => view.changes.move_by(delta, &change_keys(store, view.id)),
                Tab::History => view.history.move_by(delta, &history_keys(store, view.id)),
                Tab::Flow => {}
            },
            Some(Screen::Change(view)) => match view.focus {
                ChangeFocus::Diff => {
                    let last = store
                        .diff(view.id)
                        .map_or(0, |diff| diff::lines(diff).len().saturating_sub(1));
                    view.scroll = view.scroll.saturating_add_signed(delta).min(last);
                }
                ChangeFocus::History => {
                    let keys = change_history_keys(store, view);
                    view.history.move_by(delta, &keys);
                }
            },
            Some(Screen::Lease(view)) => {
                view.history.move_by(delta, &history_keys(store, view.task))
            }
            // Up scrolls back through the output; down returns to its end.
            Some(Screen::Attempt(view)) => {
                view.back = view
                    .back
                    .saturating_add_signed(delta.saturating_neg())
                    .min(self.live.lines.len());
            }
            Some(Screen::Import(view)) => view
                .issues
                .move_by(delta, &issue_keys(store, view.repository)),
            Some(Screen::Help) | None => {}
        }
    }

    /// Notes the task list that answered, to keep showing it while the next
    /// one loads.
    fn remember_shown(&mut self) {
        let list = self.task_list();
        if self.store.task_list(&list).is_some() {
            self.home_mut().shown = Some(list);
        }
    }

    /// Keeps every selection on its item after the lists changed.
    fn settle(&mut self) {
        let keys = self.home_keys();
        let store = &self.store;
        for screen in &mut self.screens {
            match screen {
                Screen::Home(home) => {
                    home.needs.settle(&keys.needs);
                    home.tasks.settle(&keys.tasks);
                    home.agents.settle(&keys.agents);
                    home.runners.settle(&keys.agents);
                    home.changes.settle(&keys.changes);
                    home.queues.settle(&keys.queues);
                    home.graph.settle(&keys.graph);
                    home.log.settle(&keys.log);
                    home.dead_letters.settle(&keys.dead_letters);
                    home.catalog.settle(&keys.catalog);
                    if let Some(id) = home.arriving
                        && keys.connections.contains(&id)
                    {
                        home.connections.select(id);
                        home.arriving = None;
                    }
                    home.connections.settle(&keys.connections);
                    home.documents.settle(&keys.documents);
                }
                Screen::Task(view) => {
                    view.changes.settle(&change_keys(store, view.id));
                    view.history.settle(&history_keys(store, view.id));
                }
                Screen::Change(view) => {
                    let keys = change_history_keys(store, view);
                    view.history.settle(&keys);
                }
                Screen::Lease(view) => view.history.settle(&history_keys(store, view.task)),
                Screen::Import(view) => view.issues.settle(&issue_keys(store, view.repository)),
                Screen::Attempt(_) | Screen::Help => {}
            }
        }
    }

    /// The rows of the top-level lists, as shown.
    fn home_keys(&self) -> HomeKeys {
        HomeKeys {
            needs: self.needs().iter().map(Item::key).collect(),
            tasks: self
                .visible_tasks()
                .iter()
                .map(|item| item.task.id)
                .collect(),
            agents: self.agents().iter().map(|agent| agent.id).collect(),
            changes: self
                .store
                .open_changes(self.scope)
                .iter()
                .map(|change| change.id)
                .collect(),
            queues: self
                .queued_changes()
                .iter()
                .map(|change| change.id)
                .collect(),
            graph: self.graph_ids(),
            log: self.store.log().iter().map(|entry| entry.id).collect(),
            dead_letters: self
                .store
                .dead_letters()
                .iter()
                .map(|dead| dead.id)
                .collect(),
            catalog: self.catalog_rows().iter().map(|row| row.node).collect(),
            connections: self
                .store
                .catalog()
                .map(|catalog| {
                    catalog
                        .connections_by_name()
                        .iter()
                        .map(|connection| connection.id)
                        .collect()
                })
                .unwrap_or_default(),
            documents: self
                .store
                .documents(self.document_scope())
                .iter()
                .map(|document| document.key.clone())
                .collect(),
        }
    }

    /// Where the documents view looks: the repository or project in scope,
    /// else the whole deployment.
    pub fn document_scope(&self) -> ScopeRef {
        match (self.scope.repository, self.scope.project) {
            (Some(repository), _) => ScopeRef::repository(repository.0),
            (None, Some(project)) => ScopeRef::project(project.0),
            (None, None) => ScopeRef::TENANT,
        }
    }

    /// Shows the authorization dialog and asks the runtime to begin.
    fn authorize(&mut self, authorization: Authorization) -> Vec<Effect> {
        let effect = Effect::Authorize {
            method: authorization.method,
            owner: authorization.owner.clone(),
            name: authorization.name.clone(),
        };
        self.prompt = Some(Prompt::Authorize(Box::new(authorization)));
        vec![effect]
    }

    /// The keys of the authorization dialog: open the page again, copy the
    /// code, start again after a failure, or stop.
    fn authorizing(&mut self, action: Action) -> Vec<Effect> {
        let Some(Prompt::Authorize(authorization)) = &self.prompt else {
            return Vec::new();
        };
        match action {
            Action::Cancel => {
                let browser = authorization.method == Method::Browser;
                self.prompt = None;
                self.say("stopped connecting", false);
                // A device authorization just expires on the API.
                if browser {
                    return vec![Effect::CancelBrowser];
                }
            }
            Action::Input('o') | Action::OpenPage => {
                if let Some(url) = authorization.url() {
                    return vec![Effect::Open(url.clone())];
                }
            }
            Action::Input('y') => {
                if let Some(text) = authorization.copyable() {
                    self.say(&format!("copied {text}"), false);
                    return vec![Effect::Copy(text)];
                }
            }
            Action::Input('r') if matches!(authorization.stage, Stage::Failed(_)) => {
                let again = Authorization::new(
                    authorization.method,
                    authorization.owner.clone(),
                    authorization.name.clone(),
                );
                return self.authorize(again);
            }
            _ => {}
        }
        Vec::new()
    }

    /// The authorization in progress, if it uses `method`.
    fn authorization(&mut self, method: Method) -> Option<&mut Authorization> {
        match &mut self.prompt {
            Some(Prompt::Authorize(authorization)) if authorization.method == method => {
                Some(authorization)
            }
            _ => None,
        }
    }

    /// Shows the code, copies it, and opens the page to type it on.
    fn device_started(
        &mut self,
        result: Result<DeviceAuthorizationResponse, ApiError>,
    ) -> Vec<Effect> {
        let now = self.now;
        let Some(authorization) = self
            .authorization(Method::Device)
            .filter(|authorization| authorization.stage == Stage::Starting)
        else {
            return Vec::new();
        };
        match result {
            Ok(device) => {
                let effects = vec![
                    Effect::Copy(device.user_code.clone()),
                    Effect::Open(device.verification_uri.clone()),
                ];
                authorization.device_started(device, now);
                effects
            }
            Err(error) => {
                authorization.stage = Stage::Failed(error.message);
                Vec::new()
            }
        }
    }

    fn device_polled(
        &mut self,
        id: Uuid,
        result: Result<DeviceAuthorizationPollResponse, ApiError>,
    ) -> Vec<Effect> {
        let now = self.now;
        let Some(authorization) = self
            .authorization(Method::Device)
            .filter(|authorization| authorization.device_id() == Some(id))
        else {
            return Vec::new();
        };
        match result {
            Ok(poll) if poll.status == DevicePollStatus::Completed => {
                return match poll.connection {
                    Some(connection) => self.connected(Ok(connection)),
                    None => {
                        authorization.stage = Stage::Failed(
                            "the authorization completed without a connection".to_owned(),
                        );
                        Vec::new()
                    }
                };
            }
            Ok(poll) => authorization.polled(Some(poll.interval), now),
            // The API was out of reach: ask again later, the code still runs.
            Err(error) if error.retryable => authorization.polled(None, now),
            Err(error) => authorization.stage = Stage::Failed(error.message),
        }
        Vec::new()
    }

    /// Waits for the browser to come back, and opens the provider's page.
    fn browser_started(&mut self, authorization_url: Url) -> Vec<Effect> {
        let expires_at = self.now + Duration::seconds(connect::BROWSER_WAIT_SECONDS);
        let Some(authorization) = self
            .authorization(Method::Browser)
            .filter(|authorization| authorization.stage == Stage::Starting)
        else {
            return Vec::new();
        };
        authorization.stage = Stage::Browser {
            authorization_url: authorization_url.clone(),
            expires_at,
        };
        vec![Effect::Open(authorization_url)]
    }

    /// Closes the dialog on the connection made, and selects it once listed.
    fn connected(&mut self, result: Result<ConnectionResponse, String>) -> Vec<Effect> {
        match result {
            Ok(connection) => {
                if matches!(self.prompt, Some(Prompt::Authorize(_))) {
                    self.prompt = None;
                }
                self.say(
                    &format!(
                        "connected {} ({})",
                        connection.name,
                        connection.provider.as_str()
                    ),
                    false,
                );
                self.store.invalidate([Query::Catalog]);
                self.home_mut().arriving = Some(connection.id);
            }
            Err(error) => match self.authorization(Method::Browser) {
                Some(authorization) => authorization.stage = Stage::Failed(error),
                None => self.say(&error, true),
            },
        }
        Vec::new()
    }

    fn say(&mut self, text: &str, error: bool) {
        self.toast = Some(Toast {
            text: text.to_owned(),
            error,
            until: self.now + Duration::seconds(TOAST_SECONDS),
        });
    }
}

/// The rows of each top-level list, by key.
struct HomeKeys {
    needs: Vec<ItemKey>,
    tasks: Vec<TaskId>,
    agents: Vec<AgentId>,
    changes: Vec<ChangeId>,
    queues: Vec<ChangeId>,
    graph: Vec<TaskId>,
    log: Vec<ChangeLogEntryId>,
    dead_letters: Vec<Uuid>,
    catalog: Vec<Node>,
    connections: Vec<ConnectionId>,
    documents: Vec<DocumentKey>,
}

/// The reads the confirm dialog of `operation` shows.
fn preview_of(operation: &Operation) -> Option<Query> {
    match operation {
        Operation::MoveProject {
            project_id, owner, ..
        } => Some(Query::MovePreview(PlannedMove::Project(
            *project_id,
            owner.clone(),
        ))),
        Operation::MoveRepository {
            repository_id,
            project_id,
            ..
        } => Some(Query::MovePreview(PlannedMove::Repository(
            *repository_id,
            *project_id,
        ))),
        Operation::Delete { resource, id, .. } => Some(Query::Tree(*resource, *id)),
        _ => None,
    }
}

/// Whether a move must detach what its preview lists; an error while the
/// preview is unread or names what blocks the move.
fn detaches(preview: Option<&magentos_contracts::MoveReport>) -> Result<bool, String> {
    let preview = preview.ok_or("still reading what the move would detach")?;
    if !preview.blockers.is_empty() {
        return Err(format!(
            "the move is blocked: {}",
            preview.blockers.join("; ")
        ));
    }
    Ok(!preview.detached.is_empty())
}

/// What may be created under `parent`, in the words the prompt takes.
pub fn new_kinds(parent: Option<Node>) -> &'static [&'static str] {
    match parent {
        Some(Node::Organization(_)) => &["project", "group", "organization", "user"],
        Some(Node::Group(_)) => &["group", "organization", "user"],
        Some(Node::User(_)) => &["project", "organization", "user"],
        Some(Node::Project(_) | Node::Repository(_)) => &["repository", "organization", "user"],
        Some(Node::Connection(_) | Node::Agents(_)) | None => &["organization", "user"],
    }
}

/// The resource `text` names: a kind of [`new_kinds`], then its name, and
/// for a repository its remote URL and optionally its branch.
fn new_resource(
    parent: Option<Node>,
    text: &str,
    catalog: Option<&catalog::Catalog>,
) -> Result<NewResource, String> {
    let kinds = new_kinds(parent);
    let mut words = text.split_whitespace();
    let kind = words.next().unwrap_or_default();
    if !kinds.contains(&kind) {
        return Err(format!("start with what to create: {}", kinds.join(", ")));
    }
    if kind == "user" {
        // `user <email> <display name…>`: an invitation to the identity service.
        let email = words.next().ok_or("give their email, then their name")?;
        let email = normalize_email(email).map_err(|error| error.to_string())?;
        let name = words.collect::<Vec<_>>().join(" ");
        validate_name(&name).map_err(|error| error.to_string())?;
        return Ok(NewResource::User { email, name });
    }
    let name = words.next().ok_or("give it a name")?.to_owned();
    validate_name(&name).map_err(|error| error.to_string())?;
    let catalog = catalog.ok_or("the catalog is still loading")?;
    Ok(match (kind, parent) {
        ("organization", _) => NewResource::Organization { name },
        ("group", Some(Node::Organization(organization_id))) => NewResource::Group {
            organization_id,
            parent_group_id: None,
            name,
        },
        ("group", Some(Node::Group(parent))) => NewResource::Group {
            organization_id: catalog
                .group(parent)
                .ok_or("the group is gone")?
                .organization_id,
            parent_group_id: Some(parent),
            name,
        },
        ("project", Some(Node::Organization(id))) => NewResource::Project {
            owner: ProjectOwner::Organization(id),
            name,
        },
        ("project", Some(Node::User(id))) => NewResource::Project {
            owner: ProjectOwner::User(id),
            name,
        },
        ("repository", Some(node)) => {
            let project_id = match node {
                Node::Project(id) => id,
                Node::Repository(id) => {
                    catalog
                        .repository(id)
                        .ok_or("the repository is gone")?
                        .project_id
                }
                _ => return Err("a repository goes in a project".to_owned()),
            };
            let git_remote_url = words
                .next()
                .ok_or("give the repository its remote URL after its name")?
                .parse()
                .map_err(|_| "the remote is not a URL".to_owned())?;
            let default_ref = words.next().map(|branch| {
                if branch.starts_with("refs/") {
                    branch.to_owned()
                } else {
                    format!("refs/heads/{branch}")
                }
            });
            NewResource::Repository {
                project_id,
                name,
                git_remote_url,
                default_ref,
            }
        }
        _ => return Err(format!("{kind} cannot go there")),
    })
}

/// The operation of a `grant`, `revoke`, `answer`, or `delegation` command, or
/// how to write it. They act at the deployment's scope; the CLI's
/// `magentos access` names narrower ones.
fn access_operation(name: &str, argument: &str) -> Result<Operation, String> {
    use magentos_contracts::{
        AgentId, DelegationSetting, GrantRequest, GrantSubject, Params, RequestAnswer, ScopeRef,
        UserId,
    };
    let words: Vec<&str> = argument.split_whitespace().collect();
    let uuid = |text: &str| Uuid::parse_str(text).map_err(|_| format!("{text:?} is not an ID"));
    match (name, words.as_slice()) {
        ("grant", [kind @ ("user" | "agent"), id, capability, rest @ ..]) if rest.len() <= 1 => {
            let id = uuid(id)?;
            let subject = if *kind == "user" {
                GrantSubject::User(UserId(id))
            } else {
                GrantSubject::Agent(AgentId(id))
            };
            let ttl_seconds = rest
                .first()
                .map(|ttl| magentos_client::parse_lifetime(ttl).map(u64::from))
                .transpose()?;
            Ok(Operation::GrantAccess {
                request: Box::new(GrantRequest {
                    subject,
                    capability: (*capability).to_owned(),
                    params: Params::none(),
                    scope: ScopeRef::TENANT,
                    ttl_seconds,
                }),
            })
        }
        ("revoke", [grant]) => Ok(Operation::RevokeGrant {
            grant_id: uuid(grant)?,
        }),
        ("answer", [request, verdict @ ("approve" | "deny")]) => Ok(Operation::AnswerRequest {
            request_id: uuid(request)?,
            answer: if *verdict == "approve" {
                RequestAnswer::Approve { ttl_seconds: None }
            } else {
                RequestAnswer::Deny
            },
        }),
        ("delegation", [state @ ("on" | "off")]) => Ok(Operation::SetDelegation {
            setting: DelegationSetting {
                scope: ScopeRef::TENANT,
                enabled: *state == "on",
            },
        }),
        ("grant", _) => Err("grant user|agent <id> <capability> [ttl, such as 1h]".to_owned()),
        ("revoke", _) => Err("revoke <grant id>".to_owned()),
        ("answer", _) => Err("answer <request id> approve|deny".to_owned()),
        _ => Err("delegation on|off".to_owned()),
    }
}

/// What the operator types to confirm a destructive `operation`.
pub fn confirm_word(operation: &Operation) -> &'static str {
    match operation {
        Operation::DisableAgent { .. } => DISABLE_WORD,
        _ => DESTRUCTIVE_WORD,
    }
}

/// The item whose name is `wanted`, ignoring case, or else the only one whose
/// name or ID starts with it.
fn find<'a, T>(
    items: &'a [T],
    wanted: &str,
    identity: impl Fn(&T) -> (&String, Uuid),
) -> Result<&'a T, &'static str> {
    let wanted = wanted.to_lowercase();
    if let Some(item) = items
        .iter()
        .find(|item| identity(item).0.to_lowercase() == wanted)
    {
        return Ok(item);
    }
    let mut matches = items.iter().filter(|item| {
        let (name, id) = identity(item);
        name.to_lowercase().starts_with(&wanted) || id.to_string().starts_with(&wanted)
    });
    match (matches.next(), matches.next()) {
        (Some(item), None) => Ok(item),
        (None, _) => Err("no such"),
        (Some(_), Some(_)) => Err("more than one"),
    }
}

fn issue_keys(store: &Store, repository: RepositoryId) -> Vec<String> {
    store
        .issues(repository)
        .map(|issues| {
            issues
                .issues
                .iter()
                .map(|issue| issue.external_id.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn change_keys(store: &Store, task: TaskId) -> Vec<ChangeId> {
    store.changes(task).iter().map(|change| change.id).collect()
}

fn history_keys(store: &Store, task: TaskId) -> Vec<ChangeLogEntryId> {
    store.history(task).iter().map(|entry| entry.id).collect()
}

fn change_history<'a>(store: &'a Store, view: &ChangeView) -> Vec<&'a ChangeLogEntry> {
    store
        .history(view.task)
        .iter()
        .filter(|entry| entry.table == "changes" && entry.resources.contains(&view.id.0))
        .collect()
}

fn change_history_keys(store: &Store, view: &ChangeView) -> Vec<ChangeLogEntryId> {
    change_history(store, view)
        .iter()
        .map(|entry| entry.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};
    use magentos_client::ApiError;
    use magentos_contracts::{
        ChangeKind, ConnectionOwner, Detachment, MeResponse, MoveReport, Mrn, Principal,
        ProjectOwner, ResourceKind, ResourceTreeNode, ResourceTreeResponse, TaskListItem,
        capability,
    };
    use magentos_ops::{NewResource, Operation};
    use url::Url;
    use uuid::Uuid;

    #[test]
    fn a_new_user_is_an_invitation_by_email() {
        assert_eq!(
            super::new_resource(None, "user Alice@Example.com Alice Smith", None),
            Ok(NewResource::User {
                email: "alice@example.com".to_owned(),
                name: "Alice Smith".to_owned(),
            })
        );
        assert!(super::new_resource(None, "user alice", None).is_err());
        assert!(super::new_resource(None, "user alice@example.com", None).is_err());
    }

    use super::{
        App, ChangeFocus, ChangeView, DESTRUCTIVE_WORD, Effect, Msg, Prompt, Purpose, Screen,
        StreamEvent, StreamStatus,
    };
    use crate::core::{
        action::{Action, Mode, View},
        catalog::Node,
        connect::{Authorization, Method, Stage},
        fixtures::{
            catalog, change, dead_letter, diff, entry, head, integration, issue, project,
            project_agent, repository, task,
        },
        query::{
            Answer, PlannedMove, Query, RepositoryIssues, RepositoryQueue, Scope, TaskList,
            TaskPages,
        },
    };

    /// `app` with one repository, which new tasks go to.
    fn with_repository(app: &mut App) -> magentos_contracts::RepositoryId {
        let repository = repository(project("acme").id, "app");
        let id = repository.id;
        app.store
            .seed(Query::Repositories, Answer::Repositories(vec![repository]));
        id
    }

    fn app(capabilities: &[&str], tasks: Vec<TaskListItem>) -> App {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();
        let mut app = App::new(now);
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator,
                server_version: "1.7.0".to_owned(),
                capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
            }),
        );
        app.seed_tasks(tasks);
        app.store.seed(
            Query::OpenChanges(Scope::default()),
            Answer::OpenChanges(Vec::new()),
        );
        app
    }

    fn press(app: &mut App, actions: &[Action]) -> Vec<Effect> {
        actions
            .iter()
            .flat_map(|action| app.update(Msg::Action(*action)))
            .collect()
    }

    fn runs(effects: &[Effect]) -> Vec<&Operation> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Run { operation, .. } => Some(operation),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_stuck_lease_is_released_after_confirming_with_its_epoch() {
        let stuck = task("stuck", "claimed", Some(-30));
        let id = stuck.task.id;
        let mut app = app(&[capability::TASK_RELEASE_ANY], vec![stuck]);

        let effects = press(&mut app, &[Action::Release]);
        assert!(runs(&effects).is_empty(), "nothing runs before confirming");
        assert!(matches!(app.prompt, Some(Prompt::Confirm { .. })));

        let effects = press(&mut app, &[Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::ReleaseTask {
                task_id: id,
                lease_epoch: 2
            }]
        );
        assert!(app.prompt.is_none());
        assert_eq!(app.running.len(), 1);
    }

    #[test]
    fn an_operation_the_api_does_not_offer_is_refused_before_asking() {
        let mut app = app(&[], vec![task("stuck", "claimed", Some(-30))]);

        press(&mut app, &[Action::Release]);

        assert!(app.prompt.is_none());
        assert!(app.toast.as_ref().unwrap().error);
    }

    #[test]
    fn deleting_needs_the_word_typed_out() {
        let mut app = app(
            &[capability::TASK_DELETE],
            vec![task("doomed", "failed", None)],
        );
        press(
            &mut app,
            &[Action::Delete, Action::Input('y'), Action::Submit],
        );
        assert!(app.prompt.is_some(), "y alone does not delete");

        let mut actions = vec![Action::Erase];
        actions.extend(DESTRUCTIVE_WORD.chars().map(Action::Input));
        actions.push(Action::Submit);
        let effects = press(&mut app, &actions);

        assert!(matches!(runs(&effects)[..], [Operation::DeleteTask { .. }]));
    }

    #[test]
    fn a_retryable_failure_is_retried_under_the_same_key() {
        let mut app = app(
            &[capability::TASK_RELEASE_ANY],
            vec![task("stuck", "running", Some(-1))],
        );
        let effects = press(&mut app, &[Action::Release, Action::Input('y')]);
        let Effect::Run { operation, key } = effects
            .into_iter()
            .find(|effect| matches!(effect, Effect::Run { .. }))
            .unwrap()
        else {
            unreachable!()
        };

        let mut unreachable = ApiError::validation("down");
        unreachable.code = magentos_client::API_UNREACHABLE.to_owned();
        unreachable.retryable = true;
        app.update(Msg::Ran {
            operation: operation.clone(),
            key: key.clone(),
            result: Err(unreachable),
        });
        assert!(app.toast.as_ref().unwrap().text.contains("R retries"));

        let effects = press(&mut app, &[Action::Retry]);
        assert_eq!(
            effects.first(),
            Some(&Effect::Run { operation, key }),
            "the same key replays instead of acting twice"
        );
    }

    #[test]
    fn opening_a_task_reads_it_and_closing_forgets_it() {
        let listed = task("one", "ready", None);
        let id = listed.task.id;
        let mut app = app(&[], vec![listed]);
        app.update(Msg::Action(Action::NextPane));

        let effects = press(&mut app, &[Action::Open]);

        assert_eq!(app.screen(), &Screen::Task(super::TaskView::new(id)));
        let fetched: Vec<Query> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Fetch(fetch) => Some(fetch.query.clone()),
                _ => None,
            })
            .collect();
        for query in [Query::Task(id), Query::Changes(id), Query::History(id)] {
            assert!(fetched.contains(&query), "{query:?}");
        }

        press(&mut app, &[Action::Back]);
        assert!(app.store.load(&Query::Task(id)).is_none());
    }

    #[test]
    fn a_reconnected_stream_rereads_everything_and_a_dead_one_can_be_restarted() {
        let mut app = app(&[], Vec::new());

        let effects = app.update(Msg::Stream(StreamEvent::Connected));
        assert_eq!(app.stream, StreamStatus::Live);
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::Fetch(_)))
        );

        app.update(Msg::Stream(StreamEvent::Ended(ApiError::validation(
            "revoked",
        ))));
        assert!(matches!(app.stream, StreamStatus::Down(_)));
        let effects = press(&mut app, &[Action::Reconnect]);
        assert_eq!(effects, [Effect::Follow]);
    }

    #[test]
    fn the_palette_opens_a_task_by_id_prefix_and_reports_unknown_commands() {
        let listed = task("one", "ready", None);
        let id = listed.task.id;
        let mut app = app(&[], vec![listed]);
        let prefix: String = id.0.to_string()[..6].to_owned();

        let mut actions = vec![Action::Palette];
        actions.extend(format!("task {prefix}").chars().map(Action::Input));
        actions.push(Action::Submit);
        press(&mut app, &actions);
        assert!(matches!(app.screen(), Screen::Task(view) if view.id == id));

        let mut actions = vec![Action::Palette];
        actions.extend("frobnicate".chars().map(Action::Input));
        actions.push(Action::Submit);
        press(&mut app, &actions);
        assert!(app.toast.as_ref().unwrap().text.contains("unknown command"));
    }

    #[test]
    fn the_selection_stays_on_its_task_while_the_lists_reload() {
        let [a, b, c] = ["a", "b", "c"].map(|title| task(title, "ready", None));
        let ids = [a.task.id, b.task.id, c.task.id];
        let mut app = app(&[], vec![a.clone(), b.clone(), c.clone()]);
        press(&mut app, &[Action::NextPane, Action::Down]);
        assert_eq!(app.selected_task(), Some(ids[1]));

        // A task created meanwhile lands above the selection.
        let new = task("new", "ready", None);
        app.seed_tasks(vec![new.clone(), a.clone(), b, c.clone()]);
        app.update(Msg::Tick(app.now));
        assert_eq!(app.selected_task(), Some(ids[1]), "still b");

        // b is deleted: its neighbour takes the selection, not a task above.
        app.seed_tasks(vec![new, a, c]);
        app.update(Msg::Tick(app.now));
        assert_eq!(app.selected_task(), Some(ids[2]));
    }

    #[test]
    fn a_needs_you_item_stays_selected_when_a_more_urgent_one_appears() {
        let failed = task("failed", "failed", None);
        let failed_id = failed.task.id;
        let mut app = app(&[], vec![failed.clone()]);
        // The first answer arrives as a message, like every later one.
        app.update(Msg::Tick(app.now));
        assert_eq!(app.selected_task(), Some(failed_id));

        // A stuck lease ranks above a failure.
        app.seed_tasks(vec![failed, task("stuck", "claimed", Some(-5))]);
        app.update(Msg::Tick(app.now));

        assert_eq!(app.needs()[0].title, "stuck");
        assert_eq!(app.selected_task(), Some(failed_id));
    }

    fn copied(effects: &[Effect]) -> Option<&str> {
        effects.iter().find_map(|effect| match effect {
            Effect::Copy(text) => Some(text.as_str()),
            _ => None,
        })
    }

    #[test]
    fn a_change_opens_from_its_task_with_only_its_own_history() {
        let listed = task("login", "change_proposed", None);
        let id = listed.task.id;
        let mut app = app(&[], vec![listed]);
        press(&mut app, &[Action::NextPane, Action::Open]);

        let (stale, open) = (change(id, "stale"), change(id, "proposed"));
        let (open_id, stale_id) = (open.id, stale.id);
        let status =
            |from: &str, to: &str| [("status", serde_json::json!(from), serde_json::json!(to))];
        app.store
            .seed(Query::Changes(id), Answer::Changes(vec![stale, open]));
        app.store.seed(
            Query::History(id),
            Answer::History(vec![
                entry(
                    3,
                    "changes",
                    ChangeKind::Update,
                    &[open_id.0, id.0],
                    &status("proposed", "validating"),
                ),
                entry(
                    2,
                    "changes",
                    ChangeKind::Update,
                    &[stale_id.0, id.0],
                    &status("proposed", "stale"),
                ),
                entry(1, "tasks", ChangeKind::Update, &[id.0], &[]),
            ]),
        );
        press(&mut app, &[Action::Down, Action::Open]);

        let Screen::Change(view) = app.screen().clone() else {
            panic!("expected the change screen, got {:?}", app.screen());
        };
        assert_eq!((view.id, view.task), (open_id, id));
        let history: Vec<i64> = app
            .change_history(&view)
            .iter()
            .map(|entry| entry.id.0)
            .collect();
        assert_eq!(history, [3]);

        assert_eq!(
            copied(&press(&mut app, &[Action::Copy])),
            Some(open_id.0.to_string().as_str())
        );
        assert_eq!(
            copied(&press(&mut app, &[Action::CopyCommit])),
            Some("b".repeat(40).as_str())
        );
    }

    #[test]
    fn y_copies_the_selected_task_and_shift_y_its_base_commit() {
        let listed = task("login", "ready", None);
        let id = listed.task.id;
        let mut app = app(&[], vec![listed]);
        press(&mut app, &[Action::NextPane]);

        assert_eq!(
            copied(&press(&mut app, &[Action::Copy])),
            Some(id.0.to_string().as_str())
        );
        assert_eq!(
            copied(&press(&mut app, &[Action::CopyCommit])),
            Some("a".repeat(40).as_str())
        );
        assert!(app.toast.as_ref().unwrap().text.starts_with("copied "));
    }

    #[test]
    fn deleting_a_task_closes_its_screens() {
        let listed = task("doomed", "failed", None);
        let id = listed.task.id;
        let mut app = app(&[], vec![listed]);
        app.screens.push(Screen::Task(super::TaskView::new(id)));
        let doomed = change(id, "stale");
        app.screens
            .push(Screen::Change(super::ChangeView::new(doomed.id, id)));

        app.update(Msg::Ran {
            operation: Operation::DeleteTask { task_id: id },
            key: "k".to_owned(),
            result: Ok(serde_json::Value::Null),
        });

        assert!(matches!(app.screen(), Screen::Home(_)));
    }

    fn fetched(effects: &[Effect]) -> Vec<Query> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Fetch(fetch) => Some(fetch.query.clone()),
                _ => None,
            })
            .collect()
    }

    /// Opens a prompt, replaces whatever it holds with `text`, and submits.
    fn type_in(app: &mut App, open: Action, text: &str) -> Vec<Effect> {
        let mut actions = vec![open];
        actions.extend(std::iter::repeat_n(Action::Erase, 100));
        actions.extend(text.chars().map(Action::Input));
        actions.push(Action::Submit);
        press(app, &actions)
    }

    #[test]
    fn scrolling_past_the_last_task_loads_the_next_page_and_keeps_the_list_shown() {
        let first = vec![task("a", "ready", None), task("b", "ready", None)];
        let mut app = app(&[], first.clone());
        let list = app.task_list();
        app.store.seed(
            Query::Tasks(list.clone()),
            Answer::Tasks(TaskPages {
                tasks: first.clone(),
                more: true,
            }),
        );
        press(&mut app, &[Action::NextPane]);
        assert_eq!(app.home().more_pages, 0, "not at the end yet");

        // Reaching the last loaded task asks for the next page.
        let effects = press(&mut app, &[Action::Down]);

        let next = TaskList { pages: 2, ..list };
        assert_eq!(app.task_list(), next);
        assert!(fetched(&effects).contains(&Query::Tasks(next.clone())));
        assert_eq!(
            app.visible_tasks().len(),
            2,
            "the first page stays while the next loads"
        );

        let mut both = first;
        both.push(task("c", "ready", None));
        app.store.seed(
            Query::Tasks(next),
            Answer::Tasks(TaskPages {
                tasks: both,
                more: false,
            }),
        );
        app.update(Msg::Tick(app.now));
        assert_eq!(app.visible_tasks().len(), 3);
        assert_eq!(app.selected_task(), Some(app.visible_tasks()[1].task.id));
    }

    #[test]
    fn a_project_or_repository_scopes_every_list() {
        let mut app = app(&[], Vec::new());
        let acme = project("acme");
        let other = project("other");
        let web = repository(acme.id, "web");
        let acme_id = acme.id;
        let web_id = web.id;
        app.store
            .seed(Query::Projects, Answer::Projects(vec![acme, other]));
        app.store
            .seed(Query::Repositories, Answer::Repositories(vec![web]));

        let effects = type_in(&mut app, Action::Palette, "project ACME");

        let scope = Scope {
            project: Some(acme_id),
            repository: None,
        };
        assert_eq!(app.scope, scope);
        assert_eq!(app.scope_label().as_deref(), Some("project acme"));
        let fetched = fetched(&effects);
        assert!(fetched.contains(&Query::Attention(scope)), "{fetched:?}");
        assert!(fetched.contains(&Query::OpenChanges(scope)), "{fetched:?}");
        assert!(
            fetched.contains(&Query::Tasks(app.task_list())),
            "{fetched:?}"
        );

        type_in(&mut app, Action::Palette, "repo web");
        assert_eq!(app.scope.repository, Some(web_id));
        assert_eq!(app.scope_label().as_deref(), Some("repo web"));

        type_in(&mut app, Action::Palette, "project nope");
        assert!(app.toast.as_ref().unwrap().error);
        assert_eq!(app.scope.repository, Some(web_id), "a typo changes nothing");

        type_in(&mut app, Action::Palette, "all");
        assert_eq!(app.scope, Scope::default());
    }

    #[test]
    fn a_filter_narrows_the_list_on_the_server_and_a_bad_one_changes_nothing() {
        let mut app = app(&[], vec![task("login", "failed", None)]);

        type_in(
            &mut app,
            Action::Filter,
            "status:failed tag:team=payments login",
        );

        let list = app.task_list();
        assert_eq!(list.status.as_deref(), Some("failed"));
        assert_eq!(list.tag.as_deref(), Some("team=payments"));
        assert_eq!(app.home().filter.words, ["login"]);

        type_in(&mut app, Action::Filter, "status:sleeping");
        assert!(app.toast.as_ref().unwrap().error);
        assert_eq!(app.task_list(), list);
    }

    /// A task whose holder renewed four minutes into a five-minute lease ago:
    /// past its renewal time, one minute from lapsing.
    fn silent_task() -> TaskListItem {
        let mut silent = task("silent", "claimed", Some(60));
        let lease = silent.lease.as_mut().unwrap();
        lease.renewed_at = Some(lease.expires_at - Duration::seconds(300));
        silent
    }

    fn agent(id: magentos_contracts::AgentId, name: &str) -> magentos_contracts::AgentResponse {
        magentos_contracts::AgentResponse {
            duty: "developer".to_owned(),
            id,
            mrn: magentos_contracts::Mrn::new("agent", id.0),
            project_id: magentos_contracts::ProjectId(uuid::Uuid::new_v4()),
            name: name.to_owned(),
            harness: Some("cursor".to_owned()),
            model: None,
            created_at: Utc.with_ymd_and_hms(2026, 11, 10, 9, 0, 0).unwrap(),
            disabled_at: None,
            host_id: None,
            owner_id: None,
        }
    }

    #[test]
    fn a_silent_lease_opens_its_lease_screen_and_waiting_lets_it_lapse() {
        let silent = silent_task();
        let id = silent.task.id;
        let mut app = app(&[capability::TASK_RELEASE_ANY], vec![silent]);
        assert_eq!(app.needs()[0].kind.label(), "silent");

        let effects = press(&mut app, &[Action::Open]);
        assert_eq!(app.screen(), &Screen::Lease(super::LeaseView::new(id)));
        let fetched = fetched(&effects);
        assert!(fetched.contains(&Query::History(id)), "{fetched:?}");

        press(&mut app, &[Action::Wait]);

        assert!(matches!(app.screen(), Screen::Home(_)), "back home");
        assert!(app.needs().is_empty(), "not listed until it lapses");
        assert!(app.toast.as_ref().unwrap().text.starts_with("waiting"));

        // Once it lapses, it is stuck and needs the operator again.
        app.update(Msg::Tick(app.now + Duration::seconds(61)));
        assert_eq!(app.needs()[0].kind.label(), "stuck");
    }

    #[test]
    fn the_release_dialog_can_wait_instead() {
        let mut app = app(&[capability::TASK_RELEASE_ANY], vec![silent_task()]);

        let effects = press(&mut app, &[Action::Release, Action::Input('w')]);

        assert!(runs(&effects).is_empty());
        assert!(app.prompt.is_none());
        assert!(app.needs().is_empty());
    }

    #[test]
    fn disabling_the_silent_holder_needs_the_word_typed_out() {
        let silent = silent_task();
        let holder = silent.lease.as_ref().unwrap().holder_id;
        let mut app = app(&[capability::AGENT_MANAGE], vec![silent]);
        app.store.seed(
            Query::Agents(Scope::default()),
            Answer::Agents(vec![agent(holder, "cursor-1")]),
        );
        assert_eq!(app.selected_agent(), Some(holder));

        press(&mut app, &[Action::DisableAgent, Action::Input('y')]);
        assert!(app.prompt.is_some(), "y alone does not disable");

        let mut actions = vec![Action::Erase];
        actions.extend(super::DISABLE_WORD.chars().map(Action::Input));
        actions.push(Action::Submit);
        let effects = press(&mut app, &actions);

        assert_eq!(
            runs(&effects),
            [&Operation::DisableAgent { agent_id: holder }]
        );
    }

    #[test]
    fn a_failed_task_is_requeued_with_one_more_attempt_after_confirming() {
        let failed = task("flaky", "failed", None);
        let id = failed.task.id;
        let mut app = app(&[capability::TASK_REQUEUE], vec![failed]);

        press(&mut app, &[Action::Requeue]);
        assert!(matches!(app.prompt, Some(Prompt::Confirm { .. })));
        let effects = press(&mut app, &[Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::RequeueTask {
                task_id: id,
                extra_attempts: 1
            }]
        );
    }

    #[test]
    fn a_flow_waiting_on_a_person_is_approved_from_the_task_screen() {
        let waiting = task("shaped", "done", None);
        let id = waiting.task.id;
        let mut app = app(&[capability::TASK_CREATE], vec![waiting]);
        press(&mut app, &[Action::NextPane, Action::Open]);
        let run = |status: &str| {
            serde_json::from_value(serde_json::json!({
                "id": Uuid::new_v4(), "root_task_id": id, "flow": "feature",
                "flow_scope": null, "flow_revision": 0, "step": 1,
                "step_id": "review", "attempt": 1, "status": status,
                "current_task_id": null,
                "created_at": "2026-11-10T13:00:00Z", "updated_at": "2026-11-10T13:30:00Z",
            }))
            .unwrap()
        };

        // A running flow has nothing to approve.
        app.store.seed(
            Query::Flow(id),
            Answer::Flow(Some(Box::new(run("running")))),
        );
        press(&mut app, &[Action::Approve]);
        assert!(app.prompt.is_none());

        app.store.seed(
            Query::Flow(id),
            Answer::Flow(Some(Box::new(run("waiting_approval")))),
        );
        press(&mut app, &[Action::Approve]);
        assert!(matches!(app.prompt, Some(Prompt::Confirm { .. })));
        let effects = press(&mut app, &[Action::Input('y')]);
        assert_eq!(
            runs(&effects),
            [&Operation::ApproveFlowStep { task_id: id }]
        );
    }

    #[test]
    fn only_a_stopped_task_is_offered_a_requeue() {
        let mut app = app(
            &[capability::TASK_REQUEUE],
            vec![task("busy", "claimed", Some(300))],
        );
        press(&mut app, &[Action::NextPane]);

        press(&mut app, &[Action::Requeue]);

        assert!(app.prompt.is_none());
        assert!(app.toast.as_ref().unwrap().error);
    }

    #[test]
    fn the_report_reads_its_figures_and_retries_a_dead_letter() {
        let mut app = app(&[capability::DELIVERY_MANAGE], Vec::new());
        let effects = press(&mut app, &[Action::Show(View::Report)]);
        assert_eq!(app.home().pane, super::Pane::DeadLetters);
        assert!(fetched(&effects).contains(&Query::Report));
        assert!(fetched(&effects).contains(&Query::DeadLetters));

        let dead = dead_letter("io.magentos.change.proposed.v1", ("change", Uuid::new_v4()));
        let delivery_id = dead.id;
        app.store
            .seed(Query::DeadLetters, Answer::DeadLetters(vec![dead]));
        press(&mut app, &[Action::Requeue]);
        let effects = press(&mut app, &[Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::RetryDeadLetter { delivery_id }]
        );
    }

    #[test]
    fn a_new_task_starts_from_the_head_read_when_it_was_asked_for() {
        let mut app = app(&[capability::TASK_CREATE], Vec::new());
        let repository = with_repository(&mut app);

        let effects = press(&mut app, &[Action::NewTask]);
        assert!(fetched(&effects).contains(&Query::Head(repository)));
        let mut typing: Vec<Action> = "Fix the login".chars().map(Action::Input).collect();
        typing.push(Action::Submit);
        press(&mut app, &typing);
        assert!(
            matches!(app.prompt, Some(Prompt::Input { .. })),
            "the title waits for the head"
        );

        app.store.seed(
            Query::Head(repository),
            Answer::Head(Box::new(head(repository))),
        );
        press(&mut app, &[Action::Submit]);
        let effects = press(&mut app, &[Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::CreateTask {
                repository_id: repository,
                title: "Fix the login".to_owned(),
                description: None,
                priority: None,
                base_sha: "c".repeat(40),
                issue: None,
            }]
        );
    }

    #[test]
    fn a_new_task_needs_one_repository_in_scope() {
        let mut app = app(&[capability::TASK_CREATE], Vec::new());
        let acme = project("acme").id;
        app.store.seed(
            Query::Repositories,
            Answer::Repositories(vec![repository(acme, "app"), repository(acme, "api")]),
        );

        press(&mut app, &[Action::NewTask]);

        assert!(app.prompt.is_none());
        assert!(app.toast.as_ref().unwrap().text.contains(":repo"));
    }

    #[test]
    fn an_issue_becomes_a_task_that_mirrors_it() {
        let mut app = app(&[capability::TASK_CREATE], Vec::new());
        let repository = with_repository(&mut app);

        let effects = press(&mut app, &[Action::Import]);
        assert!(matches!(app.screen(), Screen::Import(_)));
        assert!(fetched(&effects).contains(&Query::Issues(repository)));
        app.store.seed(
            Query::Issues(repository),
            Answer::Issues(Box::new(RepositoryIssues {
                head: head(repository),
                issues: vec![issue(42, "Login loops"), issue(41, "Typo")],
                more: false,
            })),
        );
        press(&mut app, &[Action::Down, Action::Open]);
        let effects = press(&mut app, &[Action::Input('y')]);

        let [Operation::CreateTask { title, issue, .. }] = &runs(&effects)[..] else {
            panic!("expected one task created: {effects:?}");
        };
        assert_eq!(title, "Typo");
        assert_eq!(issue.as_ref().unwrap().external_id, "acme/app#41");
        assert!(matches!(app.screen(), Screen::Import(_)), "more may follow");
    }

    #[test]
    fn the_queues_read_each_change_and_review_the_selected_one() {
        let mut app = app(&[capability::CHANGE_REVIEW], Vec::new());
        let effects = press(&mut app, &[Action::Show(View::Queues)]);
        assert_eq!(app.home().pane, super::Pane::Queues);
        assert!(fetched(&effects).contains(&Query::Queues(Scope::default())));

        let acme = project("acme").id;
        let first = change(magentos_contracts::TaskId(Uuid::new_v4()), "validating");
        let second = change(magentos_contracts::TaskId(Uuid::new_v4()), "validated");
        let second_id = second.id;
        app.store.seed(
            Query::Queues(Scope::default()),
            Answer::Queues(vec![
                RepositoryQueue {
                    repository: repository(acme, "app"),
                    changes: vec![first],
                },
                RepositoryQueue {
                    repository: repository(acme, "api"),
                    changes: vec![second],
                },
            ]),
        );
        app.store.seed(
            Query::Integration(second_id),
            Answer::Integration(Box::new(integration(second_id, "validated", 0))),
        );
        assert!(
            app.wanted().contains(&Query::Integration(second_id)),
            "each queued change shows its standing"
        );

        press(&mut app, &[Action::Down, Action::Approve]);
        let effects = press(&mut app, &[Action::Submit, Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::ApproveChange {
                change_id: second_id,
                note: None
            }]
        );
    }

    #[test]
    fn tab_completes_the_command_line() {
        let mut app = app(&[], Vec::new());
        app.store.seed(
            Query::Projects,
            Answer::Projects(vec![project("acme"), project("globex")]),
        );
        let mut keys = vec![Action::Palette];
        keys.extend("pro".chars().map(Action::Input));
        keys.extend([Action::Complete, Action::Input('g'), Action::Complete]);

        press(&mut app, &keys);

        assert!(matches!(
            &app.prompt,
            Some(Prompt::Input { text, .. }) if text == "project globex"
        ));
    }

    /// `api` waits on `schema`; `docs` waits on nothing yet.
    fn dependency_graph() -> (
        magentos_contracts::ListDependenciesResponse,
        [magentos_contracts::TaskResponse; 3],
    ) {
        let [schema, api, docs] =
            ["schema", "api", "docs"].map(|title| task(title, "ready", None).task);
        let graph = magentos_contracts::ListDependenciesResponse {
            dependencies: vec![magentos_contracts::TaskDependencyResponse {
                task_id: api.id,
                depends_on_task_id: schema.id,
            }],
            tasks: vec![schema.clone(), api.clone(), docs.clone()],
        };
        (graph, [schema, api, docs])
    }

    #[test]
    fn the_graph_makes_the_selected_task_wait_on_another_by_prefix() {
        let mut app = app(&[capability::TASK_CREATE], Vec::new());
        let effects = press(&mut app, &[Action::Show(View::Graph)]);
        assert_eq!(app.home().pane, super::Pane::Graph);
        assert!(fetched(&effects).contains(&Query::Dependencies(Scope::default())));
        let (graph, [schema, _, docs]) = dependency_graph();
        app.store.seed(
            Query::Dependencies(Scope::default()),
            Answer::Dependencies(Box::new(graph)),
        );

        // Depth 0 holds schema and docs, oldest first; api sits below.
        let order = app.graph_ids();
        let docs_row = order.iter().position(|id| *id == docs.id).unwrap();
        press(&mut app, &vec![Action::Down; docs_row]);
        let mut keys = vec![Action::Palette];
        let prefix = &schema.id.0.to_string()[..8];
        keys.extend(format!("depend {prefix}").chars().map(Action::Input));
        keys.push(Action::Submit);
        let effects = press(&mut app, &keys);

        assert_eq!(
            runs(&effects),
            [&Operation::AddDependency {
                task_id: docs.id,
                depends_on: schema.id
            }]
        );
    }

    /// `app` showing the catalog of [`fixtures::catalog`], its first row
    /// selected.
    fn in_catalog() -> App {
        let mut app = app(&[capability::CATALOG_MANAGE], Vec::new());
        app.store
            .seed(Query::Catalog, Answer::Catalog(Box::new(catalog())));
        app.store.seed(
            Query::Agents(Scope::default()),
            Answer::Agents(vec![project_agent(catalog().projects[0].id)]),
        );
        press(&mut app, &[Action::Show(View::Catalog)]);
        app
    }

    /// Selects the catalog row named `name`.
    fn select(app: &mut App, name: &str) {
        press(app, &[Action::Top]);
        while app
            .store
            .catalog()
            .and_then(|catalog| catalog.name(app.selected_node().unwrap()))
            != Some(name)
        {
            press(app, &[Action::Down]);
        }
    }

    #[test]
    fn the_catalog_creates_under_the_row_and_renames_it() {
        let mut app = in_catalog();
        assert_eq!(app.mode(), Mode::Catalog);
        let acme = catalog().organizations[0].id;

        let effects = type_in(&mut app, Action::NewChild, "project shop");
        let renamed = type_in(&mut app, Action::Rename, "acme-corp");
        let refused = type_in(&mut app, Action::NewChild, "repository web");

        assert_eq!(
            runs(&effects),
            [&Operation::Create(NewResource::Project {
                owner: ProjectOwner::Organization(acme),
                name: "shop".to_owned(),
            })]
        );
        assert_eq!(
            runs(&renamed),
            [&Operation::Rename {
                resource: ResourceKind::Organization,
                id: acme.0,
                name: "acme-corp".to_owned(),
            }]
        );
        assert!(runs(&refused).is_empty());
        assert!(app.toast.as_ref().is_some_and(|toast| toast.error));
    }

    #[test]
    fn a_repository_edit_sends_only_what_changed() {
        let mut app = in_catalog();
        // The repository `web` sits under the project `app`, after the group
        // of the same name.
        select(&mut app, "app");
        select_next(&mut app, "web");
        assert!(matches!(app.selected_node(), Some(Node::Repository(_))));

        press(&mut app, &[Action::Edit]);
        let Some(Prompt::Input { text, .. }) = &app.prompt else {
            panic!("the edit prompt opens");
        };
        assert_eq!(
            text,
            "remote=https://example.com/web.git ref=main approvals=1 merge=merge"
        );
        type_in(
            &mut app,
            Action::Edit,
            "remote=https://example.com/web.git ref=main approvals=2 merge=squash",
        );

        let Some(Prompt::Confirm { operation, .. }) = &app.prompt else {
            panic!("an edit is confirmed");
        };
        assert_eq!(
            &**operation,
            &Operation::EditRepository {
                repository_id: catalog().repositories[0].id,
                git_remote_url: None,
                default_ref: None,
                required_approvals: Some(2),
                merge_method: Some("squash".to_owned()),
            }
        );
    }

    /// Moves down until the row named `name`, starting below the selection.
    fn select_next(app: &mut App, name: &str) {
        while app
            .store
            .catalog()
            .and_then(|catalog| catalog.name(app.selected_node().unwrap()))
            != Some(name)
        {
            press(app, &[Action::Down]);
        }
    }

    #[test]
    fn a_move_reads_its_preview_and_detaches_only_what_it_showed() {
        let mut app = in_catalog();
        select(&mut app, "app");
        let project = catalog().projects[0].id;
        let alice = catalog().users[0].id;

        type_in(&mut app, Action::Move, "user alice");
        let planned = PlannedMove::Project(project, ProjectOwner::User(alice));
        assert!(app.wanted().contains(&Query::MovePreview(planned.clone())));
        let early = press(&mut app, &[Action::Input('y')]);
        assert!(runs(&early).is_empty(), "nothing runs before the preview");

        app.store.seed(
            Query::MovePreview(planned),
            Answer::MovePreview(MoveReport {
                blockers: Vec::new(),
                detached: vec![Detachment {
                    resource: ResourceKind::Repository,
                    id: catalog().repositories[0].id.0,
                    name: "web".to_owned(),
                    loses: "its connection github-acme".to_owned(),
                }],
            }),
        );
        let effects = press(&mut app, &[Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::MoveProject {
                project_id: project,
                owner: ProjectOwner::User(alice),
                force: true,
            }]
        );
    }

    #[test]
    fn a_blocked_move_cannot_be_confirmed() {
        let mut app = in_catalog();
        select(&mut app, "app");
        select_next(&mut app, "web");
        let repository = catalog().repositories[0].id;
        let project = catalog().projects[0].id;
        type_in(&mut app, Action::Move, "app");
        app.store.seed(
            Query::MovePreview(PlannedMove::Repository(repository, project)),
            Answer::MovePreview(MoveReport {
                blockers: vec!["the repository is already in that project".to_owned()],
                detached: Vec::new(),
            }),
        );

        let effects = press(&mut app, &[Action::Input('y')]);

        assert!(runs(&effects).is_empty());
        assert!(matches!(app.prompt, Some(Prompt::Confirm { .. })));
    }

    #[test]
    fn deleting_a_row_forces_only_when_it_owns_something() {
        let mut app = in_catalog();
        select(&mut app, "app");
        let project = catalog().projects[0].id;
        press(&mut app, &[Action::Delete]);
        assert!(
            app.wanted()
                .contains(&Query::Tree(ResourceKind::Project, project.0))
        );
        app.store.seed(
            Query::Tree(ResourceKind::Project, project.0),
            Answer::Tree(Box::new(ResourceTreeResponse {
                root: ResourceTreeNode {
                    resource: ResourceKind::Project,
                    id: project.0,
                    name: "app".to_owned(),
                    children: vec![ResourceTreeNode {
                        resource: ResourceKind::Repository,
                        id: catalog().repositories[0].id.0,
                        name: "web".to_owned(),
                        children: Vec::new(),
                    }],
                },
            })),
        );

        let mut actions: Vec<Action> = DESTRUCTIVE_WORD.chars().map(Action::Input).collect();
        actions.push(Action::Submit);
        let effects = press(&mut app, &actions);

        assert_eq!(
            runs(&effects),
            [&Operation::Delete {
                resource: ResourceKind::Project,
                id: project.0,
                name: "app".to_owned(),
                force: true,
            }]
        );
    }

    #[test]
    fn enter_on_a_repository_shows_its_tasks() {
        let mut app = in_catalog();
        select(&mut app, "app");
        select_next(&mut app, "web");

        press(&mut app, &[Action::Open]);

        assert_eq!(app.home().view, View::Tasks);
        assert_eq!(app.scope.repository, Some(catalog().repositories[0].id));
        assert_eq!(app.scope.project, Some(catalog().projects[0].id));
    }

    #[test]
    fn digits_switch_views_and_tab_cycles_the_home_panes() {
        let mut app = app(&[], vec![task("one", "ready", None)]);

        press(&mut app, &[Action::NextPane, Action::NextPane]);
        assert_eq!(app.home().pane, super::Pane::Agents);
        press(&mut app, &[Action::NextPane]);
        assert_eq!(app.home().pane, super::Pane::NeedsYou);

        let effects = press(&mut app, &[Action::Show(View::Log)]);
        assert_eq!(app.home().view, View::Log);
        assert_eq!(app.home().pane, super::Pane::Log);
        assert!(fetched(&effects).contains(&Query::Log));

        // A view key closes deeper screens.
        app.screens.push(Screen::Help);
        press(&mut app, &[Action::Show(View::Home)]);
        assert!(matches!(app.screen(), Screen::Home(_)));
        assert_eq!(app.home().pane, super::Pane::NeedsYou);
    }

    #[test]
    fn an_agent_is_working_silent_waiting_or_idle() {
        let working = task("working", "running", Some(240));
        let silent = silent_task();
        let proposed = task("proposed", "change_proposed", None);
        let ids = [
            working.lease.as_ref().unwrap().holder_id,
            silent.lease.as_ref().unwrap().holder_id,
            magentos_contracts::AgentId(uuid::Uuid::new_v4()),
            magentos_contracts::AgentId(uuid::Uuid::new_v4()),
        ];
        let mut open = change(proposed.task.id, "validated");
        open.proposed_by = ids[2];
        let mut app = app(&[], vec![working, silent, proposed]);
        app.store.seed(
            Query::OpenChanges(Scope::default()),
            Answer::OpenChanges(vec![open]),
        );
        let agents: Vec<_> = ids.iter().map(|id| agent(*id, "a")).collect();

        let activities: Vec<_> = agents.iter().map(|agent| app.activity(agent)).collect();

        assert!(matches!(activities[0], super::Activity::Working(_)));
        assert!(matches!(activities[1], super::Activity::Silent(_)));
        assert!(
            matches!(activities[2], super::Activity::Waiting(change) if change.status == "validated")
        );
        assert!(matches!(activities[3], super::Activity::Idle));
    }

    #[test]
    fn toasts_expire_with_the_clock() {
        let mut app = app(&[], Vec::new());
        press(&mut app, &[Action::Retry]);
        assert!(app.toast.is_some());

        app.update(Msg::Tick(app.now + Duration::seconds(60)));

        assert!(app.toast.is_none());
    }

    /// A console with `capabilities` showing a change of a listed task, with
    /// its integration in `status` and its diff.
    fn reviewing(capabilities: &[&str], status: &str) -> (App, magentos_contracts::ChangeId) {
        let listed = task("login", "change_proposed", None);
        let id = listed.task.id;
        let mut app = app(capabilities, vec![listed]);
        let change = change(id, status);
        let change_id = change.id;
        app.store
            .seed(Query::Changes(id), Answer::Changes(vec![change]));
        app.store.seed(
            Query::Integration(change_id),
            Answer::Integration(Box::new(integration(change_id, status, 0))),
        );
        app.store
            .seed(Query::Diff(change_id), Answer::Diff(Box::new(diff())));
        app.screens
            .push(Screen::Change(ChangeView::new(change_id, id)));
        (app, change_id)
    }

    fn view(app: &App) -> ChangeView {
        match app.screen() {
            Screen::Change(view) => view.clone(),
            other => panic!("expected the change screen, got {other:?}"),
        }
    }

    #[test]
    fn a_change_screen_reads_its_integration_and_diff() {
        let (app, change_id) = reviewing(&[], "validating");

        let wanted = app.wanted();

        assert!(wanted.contains(&Query::Integration(change_id)));
        assert!(wanted.contains(&Query::Diff(change_id)));
    }

    #[test]
    fn approving_takes_a_note_then_a_confirmation() {
        let (mut app, change_id) = reviewing(&[capability::CHANGE_REVIEW], "validated");

        press(&mut app, &[Action::Approve]);
        assert!(matches!(app.prompt, Some(Prompt::Input { .. })));
        // A note may contain the confirming key without confirming.
        let typed: Vec<Action> = "lgtm, yes".chars().map(Action::Input).collect();
        assert!(runs(&press(&mut app, &typed)).is_empty());
        press(&mut app, &[Action::Submit]);
        assert!(matches!(app.prompt, Some(Prompt::Confirm { .. })));
        let effects = press(&mut app, &[Action::Input('y')]);

        assert_eq!(
            runs(&effects),
            [&Operation::ApproveChange {
                change_id,
                note: Some("lgtm, yes".to_owned()),
            }]
        );
    }

    #[test]
    fn rejecting_without_a_note_sends_none() {
        let (mut app, change_id) = reviewing(&[capability::CHANGE_REVIEW], "validating");

        let effects = press(
            &mut app,
            &[Action::Reject, Action::Submit, Action::Input('y')],
        );

        assert_eq!(
            runs(&effects),
            [&Operation::RejectChange {
                change_id,
                note: None
            }]
        );
    }

    #[test]
    fn reviewing_needs_the_capability_and_an_open_change() {
        let (mut app, _) = reviewing(&[], "validated");
        press(&mut app, &[Action::Approve]);
        assert!(app.prompt.is_none());
        assert!(app.toast.as_ref().is_some_and(|toast| toast.error));

        let (mut app, _) = reviewing(&[capability::CHANGE_REVIEW], "integrated");
        press(&mut app, &[Action::Approve]);
        assert!(app.prompt.is_none());
        assert_eq!(
            app.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("select an open change first")
        );
    }

    #[test]
    fn diff_keys_jump_between_files_and_hunks_and_scroll_within_bounds() {
        let (mut app, _) = reviewing(&[], "validating");

        press(&mut app, &[Action::NextHunk]);
        assert_eq!(view(&app).scroll, 1, "the first hunk");
        press(&mut app, &[Action::NextHunk]);
        assert_eq!(view(&app).scroll, 4, "the second hunk");
        press(&mut app, &[Action::NextFile]);
        assert_eq!(view(&app).scroll, 7, "logo.png");
        press(&mut app, &[Action::PreviousFile]);
        assert_eq!(view(&app).scroll, 0);
        press(&mut app, &[Action::Bottom]);
        assert_eq!(view(&app).scroll, 8, "the last line");
        press(&mut app, &[Action::Down, Action::Top]);
        assert_eq!(view(&app).scroll, 0);

        press(&mut app, &[Action::NextPane, Action::Down]);
        assert_eq!(view(&app).focus, ChangeFocus::History);
        assert_eq!(view(&app).scroll, 0, "the history moves, not the diff");
    }

    #[test]
    fn c_copies_the_commands_that_check_the_result_out() {
        let (mut app, _) = reviewing(&[], "validating");

        let effects = press(&mut app, &[Action::CopyCheckout]);

        assert_eq!(
            copied(&effects),
            Some(format!(
                "git fetch origin magentos/fix-login && git checkout --detach {}",
                "b".repeat(40)
            ))
            .as_deref()
        );
    }

    fn in_connections() -> App {
        let mut app = in_catalog();
        press(&mut app, &[Action::Show(View::Connections)]);
        app
    }

    fn authorizing(app: &App) -> &Authorization {
        match &app.prompt {
            Some(Prompt::Authorize(authorization)) => authorization,
            other => panic!("no authorization dialog: {other:?}"),
        }
    }

    fn device_code() -> magentos_contracts::DeviceAuthorizationResponse {
        magentos_contracts::DeviceAuthorizationResponse {
            id: Uuid::from_u128(77),
            user_code: "WDJB-MJHT".to_owned(),
            verification_uri: "https://github.com/login/device".parse().unwrap(),
            expires_in: 900,
            interval: 5,
        }
    }

    /// A connection named `name` of organisation `acme`, as the API returns it.
    fn made(name: &str) -> magentos_contracts::ConnectionResponse {
        serde_json::from_value(serde_json::json!({
            "id": Uuid::from_u128(70), "mrn": Mrn::new("connection", Uuid::from_u128(70)),
            "owner": {"owner_type": "organization", "owner_id": catalog().organizations[0].id},
            "provider": "github", "auth_method": "o_auth", "provider_config": {},
            "name": name, "status": "active", "created_at": app(&[], Vec::new()).now,
        }))
        .unwrap()
    }

    fn polls(effects: &[Effect]) -> usize {
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::PollDevice(_)))
            .count()
    }

    #[test]
    fn c_on_a_catalog_row_connects_its_owner_by_device_code() {
        let mut app = in_catalog();
        let app_project = catalog().projects[0].id;
        select(&mut app, "app");

        let effects = type_in(&mut app, Action::Connect, "gh-web");

        assert!(effects.contains(&Effect::Authorize {
            method: Method::Device,
            owner: ConnectionOwner::Project(app_project),
            name: "gh-web".to_owned(),
        }));
        assert_eq!(authorizing(&app).stage, Stage::Starting);
        assert_eq!(app.mode(), Mode::Prompt);
    }

    #[test]
    fn connecting_needs_the_catalog_capability() {
        let mut app = in_catalog();
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator,
                server_version: "1.7.0".to_owned(),
                capabilities: Vec::new(),
            }),
        );

        press(&mut app, &[Action::Connect]);

        assert!(app.prompt.is_none());
        assert!(app.toast.as_ref().unwrap().error);
    }

    #[test]
    fn the_device_code_is_copied_its_page_opened_and_polled_on_the_clock() {
        let mut app = in_connections();
        type_in(&mut app, Action::Connect, "github in user alice");
        assert_eq!(
            authorizing(&app).owner,
            ConnectionOwner::User(catalog().users[0].id)
        );
        let start = app.now;
        let at = |seconds| Msg::Tick(start + Duration::seconds(seconds));

        let effects = app.update(Msg::DeviceStarted(Ok(device_code())));
        assert!(effects.contains(&Effect::Copy("WDJB-MJHT".to_owned())));
        assert!(effects.contains(&Effect::Open(
            "https://github.com/login/device".parse().unwrap()
        )));

        assert_eq!(polls(&app.update(at(4))), 0, "not before the interval");
        assert_eq!(polls(&app.update(at(5))), 1);
        assert_eq!(polls(&app.update(at(6))), 0, "one poll at a time");

        app.update(Msg::DevicePolled {
            id: Uuid::from_u128(77),
            result: Ok(magentos_contracts::DeviceAuthorizationPollResponse {
                status: magentos_contracts::DevicePollStatus::SlowDown,
                interval: 10,
                connection: None,
            }),
        });
        assert_eq!(polls(&app.update(at(15))), 0, "slowed down");
        assert_eq!(polls(&app.update(at(16))), 1);
    }

    #[test]
    fn a_completed_authorization_closes_the_dialog_and_selects_the_connection() {
        let mut app = in_connections();
        type_in(&mut app, Action::Connect, "zeta");
        app.update(Msg::DeviceStarted(Ok(device_code())));

        let effects = app.update(Msg::DevicePolled {
            id: Uuid::from_u128(77),
            result: Ok(magentos_contracts::DeviceAuthorizationPollResponse {
                status: magentos_contracts::DevicePollStatus::Completed,
                interval: 5,
                connection: Some(made("zeta")),
            }),
        });

        assert!(app.prompt.is_none());
        assert_eq!(app.toast.as_ref().unwrap().text, "connected zeta (github)");
        assert!(fetched(&effects).contains(&Query::Catalog));

        let mut listed = catalog();
        listed.connections.push(made("zeta"));
        app.store
            .seed(Query::Catalog, Answer::Catalog(Box::new(listed)));
        app.update(Msg::Tick(app.now));
        assert_eq!(
            app.selected_connection()
                .map(|connection| connection.name.as_str()),
            Some("zeta")
        );
    }

    #[test]
    fn a_refused_authorization_can_start_again() {
        let mut app = in_connections();
        type_in(&mut app, Action::Connect, "zeta");

        app.update(Msg::DeviceStarted(Err(ApiError::validation(
            "Device Flow is disabled for this OAuth App",
        ))));
        assert_eq!(
            authorizing(&app).stage,
            Stage::Failed("Device Flow is disabled for this OAuth App".to_owned())
        );

        let effects = press(&mut app, &[Action::Input('r')]);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Authorize { name, .. }, ..] if name == "zeta"
        ));
        assert_eq!(authorizing(&app).stage, Stage::Starting);
    }

    #[test]
    fn the_browser_flow_opens_its_page_and_stopping_it_frees_the_port() {
        let mut app = in_connections();
        let acme = catalog().organizations[0].id;

        // The selected connection's owner, under the name offered.
        let effects = press(&mut app, &[Action::ConnectInBrowser, Action::Submit]);
        assert!(effects.contains(&Effect::Authorize {
            method: Method::Browser,
            owner: ConnectionOwner::Organization(acme),
            name: "github".to_owned(),
        }));

        let page: Url = "https://github.com/login/oauth/authorize?state=s"
            .parse()
            .unwrap();
        let effects = app.update(Msg::BrowserStarted(page.clone()));
        assert!(effects.contains(&Effect::Open(page.clone())));
        assert_eq!(
            press(&mut app, &[Action::Input('y')]).first(),
            Some(&Effect::Copy(page.to_string()))
        );

        let effects = press(&mut app, &[Action::Cancel]);
        assert!(effects.contains(&Effect::CancelBrowser));
        assert!(app.prompt.is_none());
    }

    #[test]
    fn the_connections_view_renames_and_deletes_the_selected_connection() {
        let mut app = in_connections();
        let id = catalog().connections[0].id;

        press(&mut app, &[Action::Rename]);
        assert!(matches!(
            app.prompt,
            Some(Prompt::Input {
                purpose: Purpose::Rename(Node::Connection(renamed)),
                ..
            }) if renamed == id
        ));

        press(&mut app, &[Action::Cancel, Action::Delete]);
        assert!(matches!(
            app.prompt.as_ref(),
            Some(Prompt::Confirm { operation, .. }) if matches!(
                **operation,
                Operation::Delete { resource: ResourceKind::Connection, .. }
            )
        ));
    }
}
