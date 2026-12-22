//! Keys to actions, as data: the help screen is generated from the same table.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::core::action::{Action, Mode, View};

/// Where a binding applies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Everywhere,
    Home,
    Task,
    Change,
    Lease,
    /// Wherever a task is selected: the home, task, and lease screens.
    Tasks,
    /// Wherever a change is selected: the home and change screens.
    Changes,
    /// The catalog view, whose keys come before the others.
    Catalog,
    /// The connections view, whose keys come before the others.
    Connections,
}

impl Scope {
    /// Whether a binding of this scope applies on a screen of scope `place`.
    pub fn covers(self, place: Scope) -> bool {
        self == Scope::Everywhere
            || self == place
            || (self == Scope::Tasks && matches!(place, Scope::Home | Scope::Task | Scope::Lease))
            || (self == Scope::Changes && matches!(place, Scope::Home | Scope::Change))
    }
}

/// One key and the action it triggers.
#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub code: KeyCode,
    /// `CONTROL` when the key needs it; `SHIFT` is never required, so `G`
    /// matches however the terminal reports it.
    pub modifiers: KeyModifiers,
    pub action: Action,
    /// How the help screen shows the key; empty for an alias.
    pub keys: &'static str,
    pub help: &'static str,
    pub scope: Scope,
}

const fn key(
    code: KeyCode,
    action: Action,
    keys: &'static str,
    help: &'static str,
    scope: Scope,
) -> Binding {
    Binding {
        code,
        modifiers: KeyModifiers::NONE,
        action,
        keys,
        help,
        scope,
    }
}

const fn ctrl(c: char, action: Action, keys: &'static str, help: &'static str) -> Binding {
    Binding {
        code: KeyCode::Char(c),
        modifiers: KeyModifiers::CONTROL,
        action,
        keys,
        help,
        scope: Scope::Everywhere,
    }
}

use KeyCode::Char;
use Scope::{Change, Changes, Everywhere, Home, Lease, Tasks};

/// Bindings outside a prompt.
pub const NORMAL: &[Binding] = &[
    key(Char('j'), Action::Down, "j ↓", "move down", Everywhere),
    key(KeyCode::Down, Action::Down, "", "", Everywhere),
    key(Char('k'), Action::Up, "k ↑", "move up", Everywhere),
    key(KeyCode::Up, Action::Up, "", "", Everywhere),
    key(Char('g'), Action::Top, "g", "first row", Everywhere),
    key(Char('G'), Action::Bottom, "G", "last row", Everywhere),
    key(
        KeyCode::Tab,
        Action::NextPane,
        "tab",
        "next pane or tab",
        Everywhere,
    ),
    key(
        KeyCode::Enter,
        Action::Open,
        "⏎",
        "open the task or change",
        Everywhere,
    ),
    key(KeyCode::Esc, Action::Back, "esc", "back", Everywhere),
    key(Char('1'), Action::Show(View::Home), "1", "home", Everywhere),
    key(
        Char('2'),
        Action::Show(View::Tasks),
        "2",
        "tasks",
        Everywhere,
    ),
    key(
        Char('3'),
        Action::Show(View::Changes),
        "3",
        "changes",
        Everywhere,
    ),
    key(
        Char('4'),
        Action::Show(View::Agents),
        "4",
        "agents",
        Everywhere,
    ),
    key(Char('5'), Action::Show(View::Log), "5", "log", Everywhere),
    key(
        Char('6'),
        Action::Show(View::Report),
        "6",
        "interventions and dead letters",
        Everywhere,
    ),
    key(
        Char('7'),
        Action::Show(View::Queues),
        "7",
        "integration queues",
        Everywhere,
    ),
    key(
        Char('8'),
        Action::Show(View::Graph),
        "8",
        "which tasks wait on which",
        Everywhere,
    ),
    key(
        Char('9'),
        Action::Show(View::Catalog),
        "9",
        "organisations, users, projects, repositories",
        Everywhere,
    ),
    key(
        Char('0'),
        Action::Show(View::Connections),
        "0",
        "connections to GitHub",
        Everywhere,
    ),
    key(
        Char('A'),
        Action::Show(View::Analytics),
        "A",
        "metrics and alerts",
        Everywhere,
    ),
    key(
        Char('O'),
        Action::Show(View::Documents),
        "O",
        "duties, flows, limits, and other documents",
        Everywhere,
    ),
    key(
        Char('F'),
        Action::Show(View::Runners),
        "F",
        "what runners are doing",
        Everywhere,
    ),
    key(
        Char('m'),
        Action::SendMessage,
        "m",
        "message the attempt",
        Everywhere,
    ),
    key(Char('p'), Action::Drain, "p", "drain the agent", Everywhere),
    key(
        Char('u'),
        Action::Resume,
        "u",
        "resume the agent",
        Everywhere,
    ),
    key(Char('R'), Action::Release, "R", "release the lease", Tasks),
    key(
        Char('w'),
        Action::Wait,
        "w",
        "wait for the lease to lapse",
        Tasks,
    ),
    key(
        Char('D'),
        Action::DisableAgent,
        "D",
        "disable the agent",
        Tasks,
    ),
    key(
        Char('L'),
        Action::FullLog,
        "L",
        "the task's full log",
        Lease,
    ),
    key(Char('X'), Action::Delete, "X", "delete the task", Tasks),
    key(Char('n'), Action::NewTask, "n", "new task", Home),
    key(
        Char('i'),
        Action::Import,
        "i",
        "make tasks of tracker issues",
        Home,
    ),
    key(
        Char('e'),
        Action::Requeue,
        "e",
        "requeue the task or dead letter",
        Tasks,
    ),
    key(
        Char('a'),
        Action::Approve,
        "a",
        "approve the change or flow step",
        Changes,
    ),
    key(Char('x'), Action::Reject, "x", "reject the change", Changes),
    key(
        Char(']'),
        Action::NextFile,
        "] [",
        "next or previous file",
        Change,
    ),
    key(Char('['), Action::PreviousFile, "", "", Change),
    key(
        Char('}'),
        Action::NextHunk,
        "} {",
        "next or previous hunk",
        Change,
    ),
    key(Char('{'), Action::PreviousHunk, "", "", Change),
    key(Char('d'), Action::WideDiff, "d", "widen the diff", Change),
    key(
        Char('c'),
        Action::CopyCheckout,
        "c",
        "copy the checkout commands",
        Change,
    ),
    key(Char('t'), Action::Tag, "t", "set a tag", Tasks),
    key(Char('T'), Action::Untag, "T", "remove a tag", Tasks),
    key(Char('y'), Action::Copy, "y", "copy the id", Everywhere),
    key(
        Char('Y'),
        Action::CopyCommit,
        "Y",
        "copy the commit",
        Everywhere,
    ),
    key(
        Char('r'),
        Action::Retry,
        "r",
        "retry the failed operation",
        Everywhere,
    ),
    key(Char('/'), Action::Filter, "/", "filter tasks", Home),
    key(Char(':'), Action::Palette, ":", "command", Everywhere),
    ctrl('l', Action::Refresh, "ctrl-l", "read everything again"),
    ctrl('r', Action::Reconnect, "ctrl-r", "reconnect live updates"),
    key(Char('?'), Action::Help, "?", "help", Everywhere),
    key(Char('q'), Action::Quit, "q", "quit", Everywhere),
    ctrl('c', Action::Quit, "", ""),
    key(Char('h'), Action::Back, "", "", Everywhere),
];

/// Bindings of the catalog view, which win over [`NORMAL`] there.
pub const CATALOG_KEYS: &[Binding] = &[
    key(
        Char('n'),
        Action::NewChild,
        "n",
        "new, under the row",
        Scope::Catalog,
    ),
    key(Char('r'), Action::Rename, "r", "rename", Scope::Catalog),
    key(
        Char('e'),
        Action::Edit,
        "e",
        "edit lease cap, remote, ref, policy",
        Scope::Catalog,
    ),
    key(Char('m'), Action::Move, "m", "move", Scope::Catalog),
    key(
        Char('X'),
        Action::Delete,
        "X",
        "delete, with what it owns",
        Scope::Catalog,
    ),
    key(
        KeyCode::Enter,
        Action::Open,
        "⏎",
        "show its tasks",
        Scope::Catalog,
    ),
    key(
        Char('c'),
        Action::Connect,
        "c",
        "connect GitHub here, by code",
        Scope::Catalog,
    ),
    key(
        Char('C'),
        Action::ConnectInBrowser,
        "C",
        "connect GitHub here, in the browser",
        Scope::Catalog,
    ),
];

/// Bindings of the connections view, which win over [`NORMAL`] there.
pub const CONNECTIONS_KEYS: &[Binding] = &[
    key(
        Char('c'),
        Action::Connect,
        "c",
        "connect GitHub by code",
        Scope::Connections,
    ),
    key(
        Char('C'),
        Action::ConnectInBrowser,
        "C",
        "connect GitHub in the browser",
        Scope::Connections,
    ),
    key(Char('r'), Action::Rename, "r", "rename", Scope::Connections),
    key(Char('X'), Action::Delete, "X", "delete", Scope::Connections),
];

/// Whether running `action` counts as an intervention, as the key bar marks
/// it with `◆`.
pub fn intervenes(action: Action) -> bool {
    match action {
        Action::Release => magentos_ops::RELEASE_TASK.intervention,
        Action::Delete => magentos_ops::DELETE_TASK.intervention,
        Action::DisableAgent => magentos_ops::DISABLE_AGENT.intervention,
        Action::SendMessage => magentos_ops::SEND_MESSAGE.intervention,
        Action::Approve => magentos_ops::APPROVE_CHANGE.intervention,
        Action::Reject => magentos_ops::REJECT_CHANGE.intervention,
        Action::Requeue => magentos_ops::REQUEUE_TASK.intervention,
        _ => false,
    }
}

/// The action `event` triggers in `mode`, if any.
pub fn action(mode: Mode, event: KeyEvent) -> Option<Action> {
    if event.kind == KeyEventKind::Release {
        return None;
    }
    let control = event.modifiers.contains(KeyModifiers::CONTROL);
    match mode {
        Mode::Prompt => match event.code {
            Char('c') if control => Some(Action::Cancel),
            KeyCode::Esc => Some(Action::Cancel),
            KeyCode::Enter => Some(Action::Submit),
            KeyCode::Tab => Some(Action::Complete),
            KeyCode::Backspace => Some(Action::Erase),
            Char(c) if !control => Some(Action::Input(c)),
            _ => None,
        },
        Mode::Normal | Mode::Catalog | Mode::Connections => {
            let first: &[Binding] = match mode {
                Mode::Catalog => CATALOG_KEYS,
                Mode::Connections => CONNECTIONS_KEYS,
                _ => &[],
            };
            first
                .iter()
                .chain(NORMAL)
                .find(|binding| {
                    binding.code == event.code
                        && binding.modifiers.contains(KeyModifiers::CONTROL) == control
                })
                .map(|binding| binding.action)
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::{CATALOG_KEYS, CONNECTIONS_KEYS, NORMAL, action};
    use crate::core::action::{Action, Mode, View};

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn keys_map_to_actions_by_mode() {
        let q = press(KeyCode::Char('q'), KeyModifiers::NONE);

        assert_eq!(action(Mode::Normal, q), Some(Action::Quit));
        assert_eq!(action(Mode::Prompt, q), Some(Action::Input('q')));
        assert_eq!(
            action(Mode::Normal, press(KeyCode::Char('G'), KeyModifiers::SHIFT)),
            Some(Action::Bottom)
        );
        assert_eq!(
            action(
                Mode::Normal,
                press(KeyCode::Char('r'), KeyModifiers::CONTROL)
            ),
            Some(Action::Reconnect)
        );
        assert_eq!(
            action(Mode::Normal, press(KeyCode::Char('r'), KeyModifiers::NONE)),
            Some(Action::Retry)
        );
        assert_eq!(
            action(Mode::Normal, press(KeyCode::Char('3'), KeyModifiers::NONE)),
            Some(Action::Show(View::Changes))
        );
        assert_eq!(
            action(
                Mode::Prompt,
                press(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Some(Action::Cancel)
        );
    }

    #[test]
    fn no_key_is_bound_twice() {
        for table in [NORMAL, CATALOG_KEYS, CONNECTIONS_KEYS] {
            for (index, binding) in table.iter().enumerate() {
                let twin = table[index + 1..].iter().find(|other| {
                    other.code == binding.code && other.modifiers == binding.modifiers
                });
                assert!(twin.is_none(), "{:?} is bound twice", binding.code);
            }
        }
    }

    #[test]
    fn the_catalog_keys_win_in_the_catalog_only() {
        let r = press(KeyCode::Char('r'), KeyModifiers::NONE);
        let j = press(KeyCode::Char('j'), KeyModifiers::NONE);

        assert_eq!(action(Mode::Catalog, r), Some(Action::Rename));
        assert_eq!(action(Mode::Normal, r), Some(Action::Retry));
        assert_eq!(action(Mode::Catalog, j), Some(Action::Down));
    }

    #[test]
    fn c_connects_in_the_catalog_and_connections_and_copies_checkouts_elsewhere() {
        let c = press(KeyCode::Char('c'), KeyModifiers::NONE);
        let shift_c = press(KeyCode::Char('C'), KeyModifiers::SHIFT);
        let r = press(KeyCode::Char('r'), KeyModifiers::NONE);
        let zero = press(KeyCode::Char('0'), KeyModifiers::NONE);

        assert_eq!(action(Mode::Catalog, c), Some(Action::Connect));
        assert_eq!(action(Mode::Connections, c), Some(Action::Connect));
        assert_eq!(
            action(Mode::Connections, shift_c),
            Some(Action::ConnectInBrowser)
        );
        assert_eq!(action(Mode::Connections, r), Some(Action::Rename));
        assert_eq!(action(Mode::Normal, c), Some(Action::CopyCheckout));
        assert_eq!(
            action(Mode::Normal, zero),
            Some(Action::Show(View::Connections))
        );
    }
}
