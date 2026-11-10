//! Drawing the core's state, and reading keys into its actions.

mod change;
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
        Screen::Change(view) => change::render(frame, body, app, view, theme),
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
    use magentos_contracts::{ChangeKind, MeResponse, Principal, capability};
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::json;

    use super::{Chrome, draw, theme::Theme};
    use crate::core::{
        action::Action,
        app::{App, ChangeView, Msg, Screen},
        fixtures::{change, entry, task},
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
    fn a_change_shows_its_commits_and_how_its_state_moved() {
        let mut app = app();
        let id = app.store.tasks()[0].task.id;
        let change = change(id, "validating");
        app.screens
            .push(Screen::Change(ChangeView::new(change.id, id)));
        let moved = entry(
            7,
            "changes",
            ChangeKind::Update,
            &[change.id.0, id.0],
            &[("status", json!("proposed"), json!("validating"))],
        );
        app.store
            .seed(Query::Changes(id), Answer::Changes(vec![change]));
        app.store
            .seed(Query::History(id), Answer::History(vec![moved]));

        let shown = screen(&app, 120, 30);

        assert!(
            shown.contains("validating  of Fix the flaky login test"),
            "{shown}"
        );
        assert!(shown.contains("magentos/fix-login"), "{shown}");
        assert!(shown.contains(&"b".repeat(40)), "{shown}");
        assert!(shown.contains("History 1"), "{shown}");
        assert!(shown.contains("status proposed→validating"), "{shown}");
        assert!(shown.contains("copy the commit"), "{shown}");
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

    /// A running task whose holder declared a harness and a model at its claim.
    fn profiled_task() -> magentos_contracts::TaskListItem {
        let mut profiled = task("Port the parser", "running", Some(95));
        let lease = profiled.lease.as_mut().unwrap();
        lease.holder_harness = Some("opencode".to_owned());
        lease.holder_model = Some("qwen3-coder-30b".to_owned());
        profiled
    }

    #[test]
    fn the_tasks_list_shows_the_model_a_holder_declared_when_there_is_room() {
        let mut app = app();
        app.store
            .seed(Query::Tasks, Answer::Tasks(vec![profiled_task()]));

        let wide = screen(&app, 160, 48);
        assert!(wide.contains("MODEL"), "{wide}");
        assert!(wide.contains("opencode/qwen3-coder-30b"), "{wide}");

        let narrow = screen(&app, 80, 24);
        assert!(!narrow.contains("MODEL"), "{narrow}");
    }

    #[test]
    fn the_task_screen_and_its_changes_show_what_produced_them() {
        use magentos_contracts::{
            AgentId, ChangeId, ChangeResponse, RepositoryId, TaskDetailResponse,
            TaskRepositoryResponse,
        };
        use uuid::Uuid;

        let listed = profiled_task();
        let task_id = listed.task.id;
        let mut app = app();
        let same: magentos_contracts::TaskListItem =
            serde_json::from_value(serde_json::to_value(&listed).unwrap()).unwrap();
        app.store.seed(Query::Tasks, Answer::Tasks(vec![same]));
        app.update(Msg::Action(Action::NextPane));
        app.update(Msg::Action(Action::Open));
        app.store.seed(
            Query::Task(task_id),
            Answer::Task(Box::new(TaskDetailResponse {
                task: listed.task,
                project_id: magentos_contracts::ProjectId(Uuid::new_v4()),
                owner: None,
                repository: TaskRepositoryResponse {
                    id: RepositoryId(Uuid::new_v4()),
                    git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                    default_ref: "refs/heads/main".to_owned(),
                    connection_id: None,
                },
                lease: listed.lease,
                external_link: None,
            })),
        );
        app.store.seed(
            Query::Changes(task_id),
            Answer::Changes(vec![ChangeResponse {
                id: ChangeId(Uuid::new_v4()),
                task_id,
                proposed_by: AgentId(Uuid::new_v4()),
                lease_epoch: 2,
                agent_harness: Some("goose".to_owned()),
                agent_model: Some("llama-3.3-70b".to_owned()),
                base_sha: "a".repeat(40),
                result_sha: "b".repeat(40),
                branch: "magentos/x".to_owned(),
                status: "proposed".to_owned(),
                version: 1,
                created_at: app.now,
            }]),
        );

        let shown = screen(&app, 140, 40);

        assert!(shown.contains("(opencode/qwen3-coder-30b)"), "{shown}");
        assert!(shown.contains("goose/llama-3.3-70b"), "{shown}");
    }
}
