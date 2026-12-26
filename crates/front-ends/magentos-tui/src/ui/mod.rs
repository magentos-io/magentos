//! Drawing the core's state, and reading keys into its actions.

mod analytics;
mod catalog;
mod change;
mod chrome;
mod connections;
mod documents;
pub mod format;
mod graph;
mod help;
mod home;
mod import;
pub mod keymap;
mod lease;
mod live;
mod queues;
mod report;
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
    let [header, tabs, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    chrome::header(frame, header, app, chrome, theme);
    chrome::tabs(frame, tabs, app, theme);
    match app.screen() {
        Screen::Home(home) => home::render(frame, body, app, home, theme),
        Screen::Task(view) => task::render(frame, body, app, view, theme),
        Screen::Change(view) => change::render(frame, body, app, view, theme),
        Screen::Lease(view) => lease::render(frame, body, app, view, theme),
        Screen::Attempt(view) => live::attempt(frame, body, app, view, theme),
        Screen::Import(view) => import::render(frame, body, app, view, theme),
        Screen::Help => help::render(frame, body, app, theme),
    }
    chrome::footer(frame, footer, app, theme);
    if let Some(prompt) = &app.prompt {
        chrome::prompt(frame, prompt, app, theme);
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use magentos_contracts::{
        ChangeKind, ConnectionOwner, Detachment, DeviceAuthorizationResponse, MeResponse,
        MoveReport, Principal, ProjectOwner, ResourceKind, capability,
    };
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::json;

    use super::{Chrome, draw, theme::Theme};
    use crate::core::{
        action::{Action, View},
        app::{App, ChangeView, Msg, Prompt, Screen},
        connect::{Authorization, Method, Stage},
        fixtures::{
            catalog, change, dead_letter, diff, entry, head, integration, issue, project, report,
            repository, task,
        },
        query::{Answer, PlannedMove, Query, RepositoryIssues, RepositoryQueue, Scope},
    };

    fn app() -> App {
        let now = Utc.with_ymd_and_hms(2026, 11, 10, 14, 0, 0).unwrap();
        let mut app = App::new(now);
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator,
                server_version: "1.8.0".to_owned(),
                capabilities: vec![capability::TASK_RELEASE_ANY.to_owned()],
            }),
        );
        app.seed_tasks(vec![
            task("Fix the flaky login test", "claimed", Some(-30)),
            task("Add retry to the webhook", "running", Some(95)),
            task("Bump the TLS stack", "ready", None),
        ]);
        app.store.seed(
            Query::OpenChanges(Scope::default()),
            Answer::OpenChanges(Vec::new()),
        );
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
    fn the_documents_view_lists_what_the_scope_holds_with_its_content() {
        let mut app = app();
        let effects = app.update(Msg::Action(Action::Show(View::Documents)));
        let asked = effects.iter().any(|effect| {
            matches!(effect, crate::core::app::Effect::Fetch(fetch)
                if fetch.query == Query::Documents(app.document_scope()))
        });
        assert!(asked, "{effects:?}");

        let documents = json!([{
            "key": {"kind": "limits", "scope": {"scope": "tenant", "id": null}, "name": "default"},
            "revision": 3, "status": "approved", "enforced": true,
            "content_hash": "abc", "document": {"max_depth": 2},
            "updated_by": null, "updated_at": null,
        }]);
        app.store.seed(
            Query::Documents(app.document_scope()),
            Answer::Documents(serde_json::from_value(documents).unwrap()),
        );
        for (width, height) in [(80, 24), (160, 40)] {
            let shown = screen(&app, width, height);
            assert!(shown.contains("Documents  1  at tenant"), "{shown}");
            assert!(shown.contains("limits"), "{shown}");
            assert!(shown.contains("approved"), "{shown}");
            assert!(shown.contains("locked"), "{shown}");
        }
        assert!(screen(&app, 160, 40).contains("max_depth"));
    }

    #[test]
    fn the_documents_view_shows_the_limits_in_force_at_the_repository() {
        let mut app = app();
        let repository = magentos_contracts::RepositoryId(uuid::Uuid::new_v4());
        app.scope.repository = Some(repository);
        let effects = app.update(Msg::Action(Action::Show(View::Documents)));
        let asked = effects.iter().any(|effect| {
            matches!(effect, crate::core::app::Effect::Fetch(fetch)
                if fetch.query == Query::Limits(repository))
        });
        assert!(asked, "{effects:?}");

        app.store.seed(
            Query::Limits(repository),
            Answer::Limits(Box::new(
                serde_json::from_value(json!({"limits": {"max_depth": 2}, "revision": 4})).unwrap(),
            )),
        );
        let shown = screen(&app, 120, 30);
        assert!(shown.contains("Limits in force  revision 4"), "{shown}");
        assert!(shown.contains("max_depth"), "{shown}");
    }

    #[test]
    fn the_analytics_view_shows_the_days_and_the_alerts() {
        let mut app = app();
        let effects = app.update(Msg::Action(Action::Show(View::Analytics)));
        let fetched: Vec<Query> = effects
            .iter()
            .filter_map(|effect| match effect {
                crate::core::app::Effect::Fetch(fetch) => Some(fetch.query.clone()),
                _ => None,
            })
            .collect();
        assert!(
            fetched.contains(&Query::Analytics(app.scope)),
            "{fetched:?}"
        );
        assert!(fetched.contains(&Query::Alerts));

        let result = json!({
            "columns": [
                {"kind": "time", "name": "bucket"},
                {"kind": "metric", "name": "attempt.ended", "unit": "count"},
                {"kind": "metric", "name": "attempt.success_rate", "unit": "ratio"},
                {"kind": "metric", "name": "attempt.duration_p50", "unit": "seconds"},
                {"kind": "metric", "name": "usage.cost", "unit": "usd"},
            ],
            "rows": [
                ["2026-11-30T00:00:00Z", 4.0, 0.5, 754.0, 1.25],
                ["2026-12-01T00:00:00Z", 2.0, 1.0, 95.0, null],
            ],
            "freshness": {"as_of": "2026-12-01T10:15:00Z", "lag_seconds": 3.0},
            "truncated": false,
        });
        app.store.seed(
            Query::Analytics(app.scope),
            Answer::Analytics(Box::new(serde_json::from_value(result).unwrap())),
        );
        let alerts = json!({"rules": [{
            "name": "attempts.slo", "description": "95% succeed.",
            "condition": {"kind": "burn_rate", "metric": "attempt.success_rate",
                          "objective": 0.95, "factor": 6.0},
            "window_minutes": 360, "version": 1, "defined_by": "mrn:io.magentos:user:x",
            "defined_at": "2026-11-30T00:00:00Z",
            "state": {"firing": true, "value": 0.5},
        }]});
        app.store.seed(
            Query::Alerts,
            Answer::Alerts(Box::new(serde_json::from_value(alerts).unwrap())),
        );

        for (width, height) in [(80, 24), (160, 40)] {
            let shown = screen(&app, width, height);
            assert!(shown.contains("Mon 30 Nov"), "{shown}");
            assert!(shown.contains("50%"), "{shown}");
            assert!(shown.contains("13m"), "{shown}");
            assert!(shown.contains("$1.25"), "{shown}");
            assert!(shown.contains("Alerts  1  firing 1"), "{shown}");
            assert!(shown.contains("attempts.slo"), "{shown}");
        }
        // The tab bar is cut at 80 columns, before its last views.
        assert!(screen(&app, 160, 40).contains("A Analytics"));
        assert!(
            screen(&app, 160, 40).contains("waiting for the live stream"),
            "before the first snapshot"
        );
    }

    #[test]
    fn the_analytics_view_follows_the_live_stream() {
        use crate::core::live::{LiveEvent, Watch};

        let mut app = app();
        let effects = app.update(Msg::Action(Action::Show(View::Analytics)));
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                crate::core::app::Effect::Watch(Some(Watch::Analytics))
            )),
            "the view streams the live snapshot"
        );
        let task = uuid::Uuid::from_u128(0xabcdef12 << 96);
        let snapshot = json!({
            "at": app.now, "running_total": 3, "waiting_total": 4,
            "running": [{
                "task_id": task, "lease_epoch": 1, "project_id": null, "repository_id": null,
                "agent_id": null, "harness": null, "model": null, "attempt": 1,
                "claimed_at": app.now - chrono::TimeDelta::seconds(252),
                "last_renewed_at": null, "silent": true, "phase": "harness",
                "phase_started_at": null, "input_tokens": 1000, "output_tokens": 200,
                "cost_usd": 0.031,
            }],
            "queues": [], "slots": {"hosts": 1, "busy": 1, "idle": 2, "stale": 0},
            "recent": [{"minute": app.now, "claimed": 1, "ended": 2, "integrated": 1,
                        "cost_usd": 0.5}],
            "alerts": [], "freshness": {"as_of": null, "lag_seconds": null},
        });
        app.update(Msg::Live(LiveEvent::Analytics(Box::new(
            serde_json::from_value(snapshot).unwrap(),
        ))));

        let shown = screen(&app, 160, 40);
        assert!(
            shown.contains("running 3  waiting 4  slots 1/3 busy"),
            "{shown}"
        );
        assert!(shown.contains("1 claimed, 2 ended, $0.50"), "{shown}");
        assert!(shown.contains("abcdef12 harness   4m12s"), "{shown}");
        assert!(shown.contains("1200 tok    $0.03  silent"), "{shown}");

        let effects = app.update(Msg::Action(Action::Show(View::Runners)));
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                crate::core::app::Effect::Watch(Some(Watch::Fleet))
            )),
            "another view, another stream"
        );
    }

    #[test]
    fn the_analytics_view_says_when_the_service_is_missing() {
        let mut app = app();
        let effects = app.update(Msg::Action(Action::Show(View::Analytics)));
        for effect in effects {
            if let crate::core::app::Effect::Fetch(fetch) = effect {
                let missing = magentos_client::ApiError {
                    code: "NOT_FOUND".to_owned(),
                    message: "no route".to_owned(),
                    retryable: false,
                    http_status: Some(404),
                    retry_after_seconds: None,
                    idempotency_key: None,
                };
                app.update(Msg::Fetched {
                    fetch,
                    result: Err(missing),
                });
            }
        }
        let shown = screen(&app, 120, 30);
        assert!(shown.contains("is MAGENTOS_ANALYTICS_URL set?"), "{shown}");
        assert!(
            shown.contains("6 Report"),
            "the other views are unchanged: {shown}"
        );
    }

    #[test]
    fn the_report_shows_the_trend_the_ratio_and_the_dead_letters() {
        let mut app = app();
        app.update(Msg::Action(Action::Show(View::Report)));
        app.store.seed(
            Query::Report,
            Answer::Report(Box::new(report(&[(0, 1), (2, 1), (1, 2)]))),
        );
        app.store.seed(
            Query::DeadLetters,
            Answer::DeadLetters(vec![dead_letter(
                "io.magentos.change.proposed.v1",
                ("change", uuid::Uuid::new_v4()),
            )]),
        );

        for (width, height) in [(80, 24), (160, 40)] {
            let shown = screen(&app, width, height);

            assert!(shown.contains("·█▅"), "{shown}");
            assert!(shown.contains("0.75 per change merged"), "{shown}");
            assert!(shown.contains("tasks.requeue"), "{shown}");
            assert!(shown.contains("Dead letters  1"), "{shown}");
            assert!(shown.contains("change.proposed.v1"), "{shown}");
        }
        assert!(screen(&app, 160, 40).contains("git host unreachable"));
    }

    #[test]
    fn importing_lists_the_open_issues_and_confirms_the_base() {
        let mut app = app();
        let repository = repository(project("acme").id, "app");
        let id = repository.id;
        app.store
            .seed(Query::Repositories, Answer::Repositories(vec![repository]));
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator,
                server_version: "1.8.0".to_owned(),
                capabilities: vec![capability::TASK_CREATE.to_owned()],
            }),
        );
        app.update(Msg::Action(Action::Import));
        app.store.seed(
            Query::Issues(id),
            Answer::Issues(Box::new(RepositoryIssues {
                head: head(id),
                issues: vec![issue(42, "Login loops")],
                more: true,
            })),
        );

        let shown = screen(&app, 100, 24);
        assert!(shown.contains("import issues into app"), "{shown}");
        assert!(shown.contains("main @ cccccccc"), "{shown}");
        assert!(shown.contains("#42"), "{shown}");
        assert!(shown.contains("Login loops"), "{shown}");
        assert!(shown.contains("the tracker has more"), "{shown}");

        app.update(Msg::Action(Action::Open));
        let shown = screen(&app, 100, 30);
        assert!(shown.contains("Create task"), "{shown}");
        assert!(shown.contains("mirrors acme/app#42"), "{shown}");
        assert!(shown.contains("--external-id 'acme/app#42'"), "{shown}");
    }

    #[test]
    fn the_queues_group_changes_by_repository_and_stage() {
        let mut app = app();
        let id = app.visible_tasks()[0].task.id;
        let waiting = change(id, "validated");
        let waiting_id = waiting.id;
        let mut repository = repository(project("acme").id, "app");
        repository.required_approvals = 2;
        app.update(Msg::Action(Action::Show(View::Queues)));
        app.store.seed(
            Query::Queues(Scope::default()),
            Answer::Queues(vec![RepositoryQueue {
                repository,
                changes: vec![waiting, change(id, "validating")],
            }]),
        );
        let mut standing = integration(waiting_id, "validated", 1);
        standing.required_approvals = 2;
        app.store.seed(
            Query::Integration(waiting_id),
            Answer::Integration(Box::new(standing)),
        );
        app.store.seed(
            Query::Report,
            Answer::Report(Box::new(report(&[(0, 0), (3, 1)]))),
        );

        let shown = screen(&app, 140, 24);

        assert!(shown.contains("Integration queues  2 open"), "{shown}");
        assert!(shown.contains("▸ app"), "{shown}");
        assert!(shown.contains("into main · 2 approvals · merge"), "{shown}");
        assert!(shown.contains("1 checks · 1 your approval"), "{shown}");
        assert!(shown.contains("1 of 2 approvals"), "{shown}");
        assert!(
            shown.contains("◆ ·█ 3.00/merge"),
            "the header shows the trend: {shown}"
        );
    }

    #[test]
    fn tasks_of_several_repositories_say_whose_they_are() {
        let mut app = app();
        app.update(Msg::Action(Action::Show(View::Tasks)));

        let shown = screen(&app, 160, 24);

        assert!(shown.contains("REPO"), "{shown}");
        assert!(
            !screen(&app, 100, 24).contains("REPO"),
            "narrow lists skip it"
        );
    }

    #[test]
    fn the_graph_shows_what_each_task_waits_on() {
        let mut app = app();
        let [schema, api] =
            ["Add the schema", "Serve the API"].map(|title| task(title, "ready", None).task);
        app.update(Msg::Action(Action::Show(View::Graph)));
        app.store.seed(
            Query::Dependencies(Scope::default()),
            Answer::Dependencies(Box::new(magentos_contracts::ListDependenciesResponse {
                dependencies: vec![magentos_contracts::TaskDependencyResponse {
                    task_id: api.id,
                    depends_on_task_id: schema.id,
                }],
                tasks: vec![api, schema],
            })),
        );

        let shown = screen(&app, 120, 20);

        assert!(
            shown.contains("2 tasks · 1 dependencies · 1 waiting"),
            "{shown}"
        );
        assert!(shown.contains("└ Serve the API"), "{shown}");
        assert!(shown.contains("◷ Add the schema"), "{shown}");
        assert!(shown.contains("1 wait"), "{shown}");
    }

    #[test]
    fn the_catalog_is_a_tree_and_a_move_shows_what_it_detaches() {
        let mut app = app();
        let catalog = catalog();
        let (project, alice) = (catalog.projects[0].id, catalog.users[0].id);
        app.store
            .seed(Query::Catalog, Answer::Catalog(Box::new(catalog)));
        app.update(Msg::Action(Action::Show(View::Catalog)));

        let shown = screen(&app, 120, 24);

        assert!(
            shown.contains("1 organisations · 1 users · 1 projects"),
            "{shown}"
        );
        assert!(shown.contains("■ acme"), "{shown}");
        assert!(shown.contains("    ○ web"), "{shown}");
        assert!(shown.contains("    ⎇ web"), "{shown}");
        assert!(
            shown.contains("main · 1 approval · merge · via github-acme"),
            "{shown}"
        );
        assert!(shown.contains(" r  rename"), "{shown}");

        app.prompt = Some(Prompt::Confirm {
            operation: Box::new(magentos_ops::Operation::MoveProject {
                project_id: project,
                owner: ProjectOwner::User(alice),
                force: false,
            }),
            key: "key-1".to_owned(),
            typed: String::new(),
        });
        app.store.seed(
            Query::MovePreview(PlannedMove::Project(project, ProjectOwner::User(alice))),
            Answer::MovePreview(MoveReport {
                blockers: Vec::new(),
                detached: vec![Detachment {
                    resource: ResourceKind::Repository,
                    id: uuid::Uuid::nil(),
                    name: "web".to_owned(),
                    loses: "its connection github-acme".to_owned(),
                }],
            }),
        );

        let shown = screen(&app, 120, 30);

        assert!(
            shown.contains("repository web loses its connection github-acme"),
            "{shown}"
        );
        assert!(shown.contains("--force"), "{shown}");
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
        let id = app.visible_tasks()[0].task.id;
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
        assert!(shown.contains("History 1"), "{shown}");
        assert!(shown.contains("status proposed→validating"), "{shown}");
        assert!(
            shown.contains("asking the Git host for the diff"),
            "{shown}"
        );
        assert!(shown.contains("approve the change"), "{shown}");
    }

    #[test]
    fn a_change_under_review_shows_its_diff_checks_and_policy() {
        let mut app = app();
        let id = app.visible_tasks()[0].task.id;
        let change = change(id, "validated");
        let change_id = change.id;
        app.screens
            .push(Screen::Change(ChangeView::new(change_id, id)));
        app.store
            .seed(Query::Changes(id), Answer::Changes(vec![change]));
        app.store.seed(
            Query::Integration(change_id),
            Answer::Integration(Box::new(integration(change_id, "validated", 0))),
        );
        app.store
            .seed(Query::Diff(change_id), Answer::Diff(Box::new(diff())));

        for width in [120, 90] {
            let shown = screen(&app, width, 34);

            assert!(shown.contains("#7 into main"), "{shown}");
            assert!(shown.contains("0 of 1 approvals"), "{shown}");
            assert!(shown.contains("2 files +4 −2 · file 1/2"), "{shown}");
            assert!(shown.contains("▸ src/login.rs"), "{shown}");
            assert!(shown.contains("+let retries = 3;"), "{shown}");
            assert!(shown.contains("✓ test  success"), "{shown}");
        }

        app.update(Msg::Action(Action::WideDiff));
        let wide = screen(&app, 120, 34);
        assert!(!wide.contains("History"), "{wide}");
        assert!(wide.contains("logo.png"), "{wide}");
    }

    #[test]
    fn approving_says_the_worker_merges_and_shows_the_cli_command() {
        let mut app = app();
        app.store.seed(
            Query::Me,
            Answer::Me(MeResponse {
                principal: Principal::Operator,
                server_version: "1.8.0".to_owned(),
                capabilities: vec![capability::CHANGE_REVIEW.to_owned()],
            }),
        );
        let id = app.visible_tasks()[0].task.id;
        let change = change(id, "validated");
        let change_id = change.id;
        app.screens
            .push(Screen::Change(ChangeView::new(change_id, id)));
        app.store
            .seed(Query::Changes(id), Answer::Changes(vec![change]));
        app.store.seed(
            Query::Integration(change_id),
            Answer::Integration(Box::new(integration(change_id, "validated", 0))),
        );
        for action in [
            Action::Approve,
            Action::Input('o'),
            Action::Input('k'),
            Action::Submit,
        ] {
            app.update(Msg::Action(action));
        }

        let shown = screen(&app, 120, 34);

        assert!(shown.contains("Approve change"), "{shown}");
        assert!(shown.contains("counts as an intervention"), "{shown}");
        assert!(shown.contains("1 of 1 with yours"), "{shown}");
        assert!(
            shown.contains("the worker merges it into main by merge at once"),
            "{shown}"
        );
        assert!(
            shown.contains("$ magentos changes approve --change-id"),
            "{shown}"
        );
        assert!(shown.contains("--note 'ok'"), "{shown}");
    }

    #[test]
    fn the_release_dialog_says_what_releasing_does_and_the_cli_equivalent() {
        let mut app = app();
        let id = app.visible_tasks()[0].task.id;
        app.update(Msg::Action(Action::Release));

        let shown = screen(&app, 120, 40);

        assert!(shown.contains("counts as an intervention"), "{shown}");
        assert!(
            shown.contains("→ ready now · attempt 1/3 stays used"),
            "{shown}"
        );
        assert!(shown.contains("409 STALE_LEASE"), "{shown}");
        assert!(
            shown.contains(&format!("$ magentos tasks release --task-id {}", id.0)),
            "{shown}"
        );
    }

    #[test]
    fn the_lease_screen_shows_the_renewals_the_holder_and_the_timeline() {
        use magentos_contracts::{AgentId, AgentResponse, ProjectId};
        use uuid::Uuid;

        let mut app = app();
        let item = app.visible_tasks()[0].clone();
        let (id, holder) = (item.task.id, item.lease.as_ref().unwrap().holder_id);
        app.store.seed(
            Query::Agents(Scope::default()),
            Answer::Agents(vec![AgentResponse {
                duty: "developer".to_owned(),
                id: AgentId(holder.0),
                mrn: magentos_contracts::Mrn::new("agent", holder.0),
                project_id: ProjectId(Uuid::new_v4()),
                name: "cursor-1".to_owned(),
                harness: None,
                model: None,
                created_at: app.now,
                disabled_at: None,
                host_id: None,
                owner_id: None,
            }]),
        );
        let at = |minutes: i64| (app.now - chrono::Duration::minutes(minutes)).to_rfc3339();
        let mut claim = entry(2, "leases", ChangeKind::Insert, &[id.0], &[]);
        claim.after = Some(json!({ "epoch": 2 }));
        claim.occurred_at = app.now - chrono::Duration::minutes(9);
        let mut renew = entry(
            3,
            "leases",
            ChangeKind::Update,
            &[id.0],
            &[("expires_at", json!(at(4)), json!(at(0)))],
        );
        renew.after = Some(json!({ "epoch": 2 }));
        renew.occurred_at = app.now - chrono::Duration::minutes(5);
        app.store
            .seed(Query::History(id), Answer::History(vec![renew, claim]));
        app.update(Msg::Action(Action::Open));

        let shown = screen(&app, 140, 40);

        assert!(
            shown.contains("Lease  epoch 2 · cursor-1 · attempt 1/3"),
            "{shown}"
        );
        assert!(shown.contains("lapsed 30s ago"), "{shown}");
        assert!(shown.contains("▮"), "{shown}");
        assert!(shown.contains("Agent  cursor-1"), "{shown}");
        assert!(shown.contains("no change proposed"), "{shown}");
        assert!(shown.contains("Timeline"), "{shown}");
        assert!(shown.contains("release the lease ◆"), "{shown}");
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
        app.seed_tasks(vec![profiled_task()]);
        app.update(Msg::Action(Action::Show(View::Tasks)));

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
        app.seed_tasks(vec![same]);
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
                history: Vec::new(),
                requirements: Default::default(),
                reservation: None,
                verifies: None,
            })),
        );
        app.store.seed(
            Query::Changes(task_id),
            Answer::Changes(vec![ChangeResponse {
                id: ChangeId(Uuid::new_v4()),
                mrn: magentos_contracts::Mrn::new("change", Uuid::new_v4()),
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

    #[test]
    fn the_connections_view_lists_them_beside_the_selected_one() {
        let mut app = app();
        app.store
            .seed(Query::Catalog, Answer::Catalog(Box::new(catalog())));
        app.update(Msg::Action(Action::Show(View::Connections)));

        for (width, height) in [(80, 30), (140, 30)] {
            let shown = screen(&app, width, height);

            assert!(shown.contains("Connections  1"), "{shown}");
            assert!(shown.contains("github-acme"), "{shown}");
            assert!(shown.contains("org acme"), "{shown}");
            assert!(shown.contains("github · oauth"), "{shown}");
            assert!(shown.contains("⎇ web"), "{shown}");
            assert!(shown.contains("r rename · X delete"), "{shown}");
        }
        assert!(screen(&app, 140, 30).contains("0 Connections"));
    }

    #[test]
    fn the_device_dialog_shows_the_code_and_where_to_type_it() {
        let mut app = app();
        app.store
            .seed(Query::Catalog, Answer::Catalog(Box::new(catalog())));
        let owner = ConnectionOwner::Organization(catalog().organizations[0].id);
        let mut authorization = Authorization::new(Method::Device, owner, "github".to_owned());
        authorization.device_started(
            DeviceAuthorizationResponse {
                id: uuid::Uuid::from_u128(77),
                user_code: "WDJB-MJHT".to_owned(),
                verification_uri: "https://github.com/login/device".parse().unwrap(),
                expires_in: 900,
                interval: 5,
            },
            app.now,
        );
        app.prompt = Some(Prompt::Authorize(Box::new(authorization)));

        let shown = screen(&app, 120, 30);

        assert!(shown.contains("Connect GitHub by code"), "{shown}");
        assert!(shown.contains("for org acme"), "{shown}");
        assert!(shown.contains("WDJB-MJHT"), "{shown}");
        assert!(shown.contains("https://github.com/login/device"), "{shown}");
        assert!(shown.contains("expires in 15:00"), "{shown}");
    }

    #[test]
    fn the_browser_dialog_names_the_port_the_redirect_comes_back_to() {
        let mut app = app();
        let owner = ConnectionOwner::Organization(catalog().organizations[0].id);
        let mut authorization = Authorization::new(Method::Browser, owner, "github".to_owned());
        authorization.stage = Stage::Browser {
            authorization_url: "https://github.com/login/oauth/authorize?state=s"
                .parse()
                .unwrap(),
            expires_at: app.now + chrono::Duration::seconds(300),
        };
        app.prompt = Some(Prompt::Authorize(Box::new(authorization)));

        let shown = screen(&app, 120, 30);

        assert!(shown.contains("Connect GitHub in the browser"), "{shown}");
        assert!(shown.contains("127.0.0.1:50209"), "{shown}");
        assert!(shown.contains("gives up in 05:00"), "{shown}");
    }
}
