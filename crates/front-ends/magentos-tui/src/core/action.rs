//! What the operator asked for, whatever key or click it came from.

/// One intent. The terminal maps keys to these through its keymap; another
/// front end could map buttons to the same ones.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// Leave the console.
    Quit,
    /// Show the key bindings.
    Help,
    /// Close the current screen.
    Back,
    /// Move the selection up one row.
    Up,
    /// Move the selection down one row.
    Down,
    /// Select the first row.
    Top,
    /// Select the last row.
    Bottom,
    /// Switch to the next pane or tab.
    NextPane,
    /// Open the selected task or change.
    Open,
    /// Read everything on screen again.
    Refresh,
    /// Filter the task list.
    Filter,
    /// Type a command.
    Palette,
    /// Show one of the top-level views.
    Show(View),
    /// Release the selected task's lease.
    Release,
    /// Leave a silent agent's lease to lapse on its own, and stop listing it
    /// as needing the operator until it does.
    Wait,
    /// Disable the selected agent and every token it holds.
    DisableAgent,
    /// Tell the agent of the attempt shown something.
    SendMessage,
    /// Ask the selected agent to claim no more tasks.
    Drain,
    /// Let the selected agent claim tasks again.
    Resume,
    /// Open the selected task's whole history.
    FullLog,
    /// Delete the selected task.
    Delete,
    /// Create a task on the head of the repository in scope.
    NewTask,
    /// Make tasks of the open issues of the repository in scope.
    Import,
    /// Send the selected failed or blocked task back to the queue, or the
    /// selected dead letter back to the worker.
    Requeue,
    /// Approve the selected change, with a note.
    Approve,
    /// Reject the selected change, with a note.
    Reject,
    /// Jump to the next file of the diff.
    NextFile,
    /// Jump to the previous file of the diff.
    PreviousFile,
    /// Jump to the next hunk of the diff.
    NextHunk,
    /// Jump to the previous hunk of the diff.
    PreviousHunk,
    /// Give the diff the whole screen, or give the rest back.
    WideDiff,
    /// Copy the commands that check the change's result out locally.
    CopyCheckout,
    /// Set a tag on the selected task.
    Tag,
    /// Remove a tag from the selected task.
    Untag,
    /// Copy the selected ID to the clipboard.
    Copy,
    /// Copy the selected commit to the clipboard: a task's base, or a
    /// change's result.
    CopyCommit,
    /// Run the last failed operation again, under the same key.
    Retry,
    /// Follow the change log again after it stopped for good.
    Reconnect,
    /// Type a character into the open prompt.
    Input(char),
    /// Erase the last character of the open prompt.
    Erase,
    /// Accept the open prompt.
    Submit,
    /// Complete the command typed so far.
    Complete,
    /// Close the open prompt without acting.
    Cancel,
    /// Create a resource under the selected catalog row.
    NewChild,
    /// Rename the selected catalog row.
    Rename,
    /// Edit the settings of the selected project or repository.
    Edit,
    /// Move the selected group, project, or repository.
    Move,
    /// Connect a provider account by device code.
    Connect,
    /// Connect a provider account in the browser on this machine.
    ConnectInBrowser,
    /// Open the authorization page again.
    OpenPage,
}

/// The top-level views, one key each.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum View {
    /// What needs the operator, the tasks, and the agents at a glance.
    #[default]
    Home,
    /// Every task.
    Tasks,
    /// The changes still open.
    Changes,
    /// Every agent and what it is doing.
    Agents,
    /// What every runner is doing now.
    Runners,
    /// The latest commits of the change log.
    Log,
    /// How often the operator stepped in, and the dead letters.
    Report,
    /// Each repository's open changes, by how far their integration got.
    Queues,
    /// Which tasks wait on which.
    Graph,
    /// Organisations, users, groups, projects, and repositories, as a tree.
    Catalog,
    /// The provider accounts Magentos reads and pushes through.
    Connections,
    /// The last days' metrics, and where the alert rules stand.
    Analytics,
    /// The duty matrices, flows, limits, and other documents in scope.
    Documents,
}

impl View {
    /// Every view, in the order of their keys.
    pub const ALL: [View; 13] = [
        View::Home,
        View::Tasks,
        View::Changes,
        View::Agents,
        View::Runners,
        View::Log,
        View::Report,
        View::Queues,
        View::Graph,
        View::Catalog,
        View::Connections,
        View::Analytics,
        View::Documents,
    ];

    /// The key that shows the view, as the tab bar names it.
    pub fn key(self) -> &'static str {
        match self {
            View::Home => "1",
            View::Tasks => "2",
            View::Changes => "3",
            View::Agents => "4",
            View::Runners => "F",
            View::Log => "5",
            View::Report => "6",
            View::Queues => "7",
            View::Graph => "8",
            View::Catalog => "9",
            View::Connections => "0",
            View::Analytics => "A",
            View::Documents => "O",
        }
    }

    /// The view's name in the tab bar and the palette.
    pub fn name(self) -> &'static str {
        match self {
            View::Home => "Home",
            View::Tasks => "Tasks",
            View::Changes => "Changes",
            View::Agents => "Agents",
            View::Runners => "Runners",
            View::Log => "Log",
            View::Report => "Report",
            View::Queues => "Queues",
            View::Graph => "Graph",
            View::Catalog => "Catalog",
            View::Connections => "Connections",
            View::Analytics => "Analytics",
            View::Documents => "Documents",
        }
    }
}

/// Which set of key bindings applies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Keys navigate and act.
    Normal,
    /// The catalog view's keys come first, then the others.
    Catalog,
    /// The connections view's keys come first, then the others.
    Connections,
    /// Keys type into a prompt.
    Prompt,
}
