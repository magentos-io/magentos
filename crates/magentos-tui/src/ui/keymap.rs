//! Keys to actions, as data: the help screen is generated from the same table.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::core::action::{Action, Mode};

/// Where a binding applies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Everywhere,
    Home,
    Task,
    Change,
    /// Wherever a task is selected: the home and task screens.
    Tasks,
}

impl Scope {
    /// Whether a binding of this scope applies on a screen of scope `place`.
    pub fn covers(self, place: Scope) -> bool {
        self == Scope::Everywhere
            || self == place
            || (self == Scope::Tasks && matches!(place, Scope::Home | Scope::Task))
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
use Scope::{Everywhere, Home, Tasks};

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
    key(Char('r'), Action::Release, "r", "release the lease", Tasks),
    key(Char('d'), Action::Delete, "d", "delete the task", Tasks),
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
        Char('R'),
        Action::Retry,
        "R",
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
            KeyCode::Backspace => Some(Action::Erase),
            Char(c) if !control => Some(Action::Input(c)),
            _ => None,
        },
        Mode::Normal => NORMAL
            .iter()
            .find(|binding| {
                binding.code == event.code
                    && binding.modifiers.contains(KeyModifiers::CONTROL) == control
            })
            .map(|binding| binding.action),
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::{NORMAL, action};
    use crate::core::action::{Action, Mode};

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
            action(
                Mode::Prompt,
                press(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Some(Action::Cancel)
        );
    }

    #[test]
    fn no_key_is_bound_twice() {
        for (index, binding) in NORMAL.iter().enumerate() {
            let twin = NORMAL[index + 1..]
                .iter()
                .find(|other| other.code == binding.code && other.modifiers == binding.modifiers);
            assert!(twin.is_none(), "{:?} is bound twice", binding.code);
        }
    }
}
