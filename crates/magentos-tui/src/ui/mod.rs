//! Drawing the core's state, and reading keys into its actions.

mod chrome;
pub mod format;
mod help;
mod home;
pub mod keymap;
mod task;
pub mod theme;

use ratatui::{
    Frame,
    layout::{Constraint, Layout},
};

use crate::core::app::{App, Screen};
use theme::Theme;

/// What the frame shows besides the core's state.
#[derive(Clone, Debug)]
pub struct Chrome {
    /// The API the console talks to, as the operator configured it.
    pub api: String,
}

/// Draws the whole console.
pub fn draw(frame: &mut Frame, app: &App, chrome: &Chrome, theme: &Theme) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    chrome::header(frame, header, app, chrome, theme);
    match app.screen() {
        Screen::Home(home) => home::render(frame, body, app, home, theme),
        Screen::Task(view) => task::render(frame, body, app, view, theme),
        Screen::Help => help::render(frame, body, app, theme),
    }
    chrome::footer(frame, footer, app, theme);
    if let Some(prompt) = &app.prompt {
        chrome::prompt(frame, prompt, theme);
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use magentos_contracts::{MeResponse, Principal, capability};
    use ratatui::{Terminal, backend::TestBackend};

    use super::{Chrome, draw, theme::Theme};
    use crate::core::{
        action::Action,
        app::{App, Msg},
        attention::tests::task,
        query::{Answer, Query},
    };

    fn app() -> App {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();
        let mut app = App::new(now);
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator { label: None },
                server_version: "1.8.0".to_owned(),
                capabilities: vec![capability::TASK_RELEASE_ANY.to_owned()],
            }),
        );
        app.store.seed(
            Query::Tasks,
            Answer::Tasks(vec![
                task("Fix the flaky login test", "claimed", Some(-30)),
                task("Add retry to the webhook", "running", Some(95)),
                task("Bump the TLS stack", "ready", None),
            ]),
        );
        app.store
            .seed(Query::OpenChanges, Answer::OpenChanges(Vec::new()));
        app
    }

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let chrome = Chrome {
            api: "http://localhost:8080/".to_owned(),
        };
        terminal
            .draw(|frame| draw(frame, app, &chrome, &Theme::plain()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        buffer
            .content
            .chunks(buffer.area.width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn home_shows_the_stuck_lease_first_and_every_task() {
        for (width, height) in [(80, 24), (160, 48)] {
            let shown = screen(&app(), width, height);

            assert!(shown.contains("MAGENTOS"), "{shown}");
            assert!(shown.contains("Needs you  1"), "{shown}");
            assert!(shown.contains("stuck"), "{shown}");
            assert!(shown.contains("Tasks  3"), "{shown}");
            assert!(shown.contains("Bump the TLS stack"), "{shown}");
        }
    }

    #[test]
    fn a_confirmation_names_the_operation_and_its_key() {
        let mut app = app();
        app.update(Msg::Action(Action::Release));

        let shown = screen(&app, 100, 30);

        assert!(shown.contains("Release lease"), "{shown}");
        assert!(shown.contains("epoch 2"), "{shown}");
        assert!(
            shown.contains("key tui-io.magentos.task.release-"),
            "{shown}"
        );
    }

    #[test]
    fn help_lists_keys_and_which_operations_the_token_has() {
        let mut app = app();
        app.update(Msg::Action(Action::Help));

        let shown = screen(&app, 120, 32);

        assert!(shown.contains("release the lease"), "{shown}");
        assert!(
            shown.contains("Delete task  not offered to this token"),
            "{shown}"
        );
    }
}
