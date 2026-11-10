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
    /// Release the selected task's lease.
    Release,
    /// Delete the selected task.
    Delete,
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
    /// Close the open prompt without acting.
    Cancel,
}

/// Which set of key bindings applies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Keys navigate and act.
    Normal,
    /// Keys type into a prompt.
    Prompt,
}
