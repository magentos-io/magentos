//! The console's state and the one function that changes it.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use magentos_client::ApiError;
use magentos_contracts::{
    ChangeId, ChangeLogCommit, ChangeLogEntry, ChangeLogEntryId, ChangeResponse, ResourceKind,
    TagKey, TagSelector, TaskId, TaskListItem, capability,
};
use magentos_ops::{Danger, Operation};
use serde_json::Value;
use uuid::Uuid;

use super::{
    action::{Action, Mode},
    attention::{self, Item, ItemKey, short_id},
    cursor::Cursor,
    filter::Filter,
    query::{Answer, MAX_TASK_PAGES, Query, Scope, TaskList, TaskPages},
    store::{Fetch, Store},
    sync,
};

/// How long a message stays in the status line.
const TOAST_SECONDS: i64 = 6;
/// What the operator types to confirm a destructive operation.
pub const DESTRUCTIVE_WORD: &str = "delete";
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
    Tick(DateTime<Utc>),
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
    /// Put text on the clipboard of the operator's terminal.
    Copy(String),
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
    Home(Home),
    Task(TaskView),
    Change(ChangeView),
    Help,
}

/// The home screen: what needs the operator, and every task.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Home {
    pub pane: Pane,
    /// Selection in the needs-you list.
    pub needs: Cursor<ItemKey>,
    /// Selection in the task list.
    pub tasks: Cursor<TaskId>,
    /// What the task list is filtered by.
    pub filter: Filter,
    /// Pages of the task list to load beyond the first.
    pub more_pages: u8,
    /// The last task list that answered, shown while another one loads.
    pub shown: Option<TaskList>,
}

/// The two lists of the home screen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Pane {
    #[default]
    NeedsYou,
    Tasks,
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

/// One change of a task in detail.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeView {
    pub id: ChangeId,
    /// The task the change was proposed for.
    pub task: TaskId,
    /// Selection in the change's history.
    pub history: Cursor<ChangeLogEntryId>,
}

impl ChangeView {
    /// A change screen for change `id` of `task`.
    pub fn new(id: ChangeId, task: TaskId) -> Self {
        Self {
            id,
            task,
            history: Cursor::default(),
        }
    }
}

/// The lists of the task screen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Changes,
    History,
}

/// A question the console asks before acting.
#[derive(Clone, Debug, PartialEq)]
pub enum Prompt {
    /// Confirm an operation, which runs under `key` once confirmed.
    Confirm {
        operation: Operation,
        key: String,
        /// What the operator typed, for a destructive operation.
        typed: String,
    },
    /// Read a line of text.
    Input { purpose: Purpose, text: String },
}

/// What a line of text is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    Filter,
    SetTag(TaskId),
    RemoveTag(TaskId),
    Command,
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
    pub quit: bool,
}

impl App {
    /// A console showing the home screen at `now`.
    pub fn new(now: DateTime<Utc>) -> Self {
        Self {
            store: Store::default(),
            scope: Scope::default(),
            screens: vec![Screen::Home(Home::default())],
            prompt: None,
            stream: StreamStatus::Connecting,
            toast: None,
            now,
            running: Vec::new(),
            retry: None,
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
            Msg::Tick(now) => {
                self.now = now;
                if self.toast.as_ref().is_some_and(|toast| toast.until <= now) {
                    self.toast = None;
                }
                Vec::new()
            }
        };
        self.remember_shown();
        self.settle();
        effects.extend(self.refresh());
        effects
    }

    /// Which key bindings apply.
    pub fn mode(&self) -> Mode {
        if self.prompt.is_some() {
            Mode::Prompt
        } else {
            Mode::Normal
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
        attention::needs_you(
            self.store.attention(self.scope),
            self.store.open_changes(self.scope),
            title,
            self.now,
        )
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
                Pane::NeedsYou => {
                    let needs = self.needs();
                    needs
                        .get(home.needs.index(needs.iter().map(Item::key)))
                        .map(|item| item.task_id)
                }
                Pane::Tasks => {
                    let tasks = self.visible_tasks();
                    tasks
                        .get(home.tasks.index(tasks.iter().map(|item| item.task.id)))
                        .map(|item| item.task.id)
                }
            },
            Screen::Task(view) => Some(view.id),
            Screen::Change(_) | Screen::Help => None,
        }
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
        ]
        .into();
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
                ]),
                // A change is read from its task's changes and history.
                Screen::Change(view) => wanted.extend([
                    Query::Task(view.task),
                    Query::Changes(view.task),
                    Query::History(view.task),
                ]),
                Screen::Home(_) | Screen::Help => {}
            }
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
                    home.pane = match home.pane {
                        Pane::NeedsYou => Pane::Tasks,
                        Pane::Tasks => Pane::NeedsYou,
                    };
                }
                Some(Screen::Task(view)) => {
                    view.tab = match view.tab {
                        Tab::Changes => Tab::History,
                        Tab::History => Tab::Changes,
                    };
                }
                _ => {}
            },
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
            Action::Release => self.ask_release(),
            Action::Delete => {
                if let Some(task_id) = self.selected_task() {
                    self.ask(Operation::DeleteTask { task_id });
                }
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
            Action::Input(_) | Action::Erase | Action::Submit => {}
        }
        Vec::new()
    }

    fn prompted(&mut self, action: Action) -> Vec<Effect> {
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
                if operation.spec().danger != Danger::Destructive || typed == DESTRUCTIVE_WORD {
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

    fn confirmed(&mut self) -> Vec<Effect> {
        match self.prompt.take() {
            Some(Prompt::Confirm { operation, key, .. }) => vec![self.run(operation, key)],
            other => {
                self.prompt = other;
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
            "retry" => Action::Retry,
            "reconnect" => Action::Reconnect,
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
                let mut matches: Vec<TaskId> = self
                    .loaded_tasks()
                    .map(|pages| pages.tasks.as_slice())
                    .unwrap_or_default()
                    .iter()
                    .chain(self.store.attention(self.scope))
                    .map(|item| item.task.id)
                    .filter(|id| !argument.is_empty() && id.0.to_string().starts_with(argument))
                    .collect();
                matches.sort_by_key(|id| id.0);
                matches.dedup();
                match matches.as_slice() {
                    [id] => self.open(*id),
                    [] => self.say(&format!("no task starts with {argument:?}"), true),
                    _ => self.say(&format!("several tasks start with {argument:?}"), true),
                }
                return Vec::new();
            }
            other => {
                self.say(&format!("unknown command {other:?}; see ? for help"), true);
                return Vec::new();
            }
        };
        self.act(action)
    }

    /// The screen `Open` leads to from the current one.
    fn opened(&self) -> Option<Screen> {
        match self.screen() {
            Screen::Home(_) => self
                .selected_task()
                .map(|id| Screen::Task(TaskView::new(id))),
            Screen::Task(view) if view.tab == Tab::Changes => {
                let changes = self.store.changes(view.id);
                let change =
                    changes.get(view.changes.index(changes.iter().map(|change| change.id)))?;
                Some(Screen::Change(ChangeView::new(change.id, view.id)))
            }
            Screen::Task(_) | Screen::Change(_) | Screen::Help => None,
        }
    }

    /// What `Copy` (an ID) or `CopyCommit` (a commit) copies here: the
    /// selected task's, or the change's on a change screen.
    fn copyable(&self, commit: bool) -> Option<String> {
        match self.screen() {
            Screen::Home(_) | Screen::Task(_) => {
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

    /// Asks the operator to confirm `operation`, if the API offers it.
    fn ask(&mut self, operation: Operation) {
        if !self.offered(operation.spec().capability) {
            return;
        }
        let key = operation.new_key(SURFACE);
        self.prompt = Some(Prompt::Confirm {
            operation,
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
        };
        match result {
            Ok(_) => {
                self.say(&format!("{}: done", operation.spec().title), false);
                if let Operation::DeleteTask { task_id } = operation {
                    self.screens.retain(|screen| match screen {
                        Screen::Task(view) => view.id != task_id,
                        Screen::Change(view) => view.task != task_id,
                        Screen::Home(_) | Screen::Help => true,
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
                Query::Tasks(_) | Query::Attention(_) | Query::OpenChanges(_)
            )
        });
        if let Some(task) = task {
            self.store.invalidate([
                Query::Task(task),
                Query::Changes(task),
                Query::History(task),
                Query::Tags(task),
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
        let (needs, tasks) = self.home_keys();
        let store = &self.store;
        let more = self.loaded_tasks().is_some_and(|pages| pages.more);
        match self.screens.last_mut() {
            Some(Screen::Home(home)) => match home.pane {
                Pane::NeedsYou => home.needs.move_by(delta, &needs),
                Pane::Tasks => {
                    home.tasks.move_by(delta, &tasks);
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
            },
            Some(Screen::Change(view)) => {
                let keys = change_history_keys(store, view);
                view.history.move_by(delta, &keys);
            }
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
        let (needs, tasks) = self.home_keys();
        let store = &self.store;
        for screen in &mut self.screens {
            match screen {
                Screen::Home(home) => {
                    home.needs.settle(&needs);
                    home.tasks.settle(&tasks);
                }
                Screen::Task(view) => {
                    view.changes.settle(&change_keys(store, view.id));
                    view.history.settle(&history_keys(store, view.id));
                }
                Screen::Change(view) => {
                    let keys = change_history_keys(store, view);
                    view.history.settle(&keys);
                }
                Screen::Help => {}
            }
        }
    }

    /// The rows of the home lists, as shown.
    fn home_keys(&self) -> (Vec<ItemKey>, Vec<TaskId>) {
        let needs = self.needs().iter().map(Item::key).collect();
        let tasks = self
            .visible_tasks()
            .iter()
            .map(|item| item.task.id)
            .collect();
        (needs, tasks)
    }

    fn say(&mut self, text: &str, error: bool) {
        self.toast = Some(Toast {
            text: text.to_owned(),
            error,
            until: self.now + Duration::seconds(TOAST_SECONDS),
        });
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
    use magentos_contracts::{ChangeKind, MeResponse, Principal, TaskListItem, capability};
    use magentos_ops::Operation;

    use super::{App, DESTRUCTIVE_WORD, Effect, Msg, Prompt, Screen, StreamEvent, StreamStatus};
    use crate::core::{
        action::Action,
        fixtures::{change, entry, project, repository, task},
        query::{Answer, Query, Scope, TaskList, TaskPages},
    };

    fn app(capabilities: &[&str], tasks: Vec<TaskListItem>) -> App {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();
        let mut app = App::new(now);
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator { label: None },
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

    #[test]
    fn toasts_expire_with_the_clock() {
        let mut app = app(&[], Vec::new());
        press(&mut app, &[Action::Retry]);
        assert!(app.toast.is_some());

        app.update(Msg::Tick(app.now + Duration::seconds(60)));

        assert!(app.toast.is_none());
    }
}
