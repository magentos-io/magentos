//! The parts around every screen: header, footer, and prompts.

use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};

use std::collections::BTreeMap;

use magentos_client::oauth::DEFAULT_CALLBACK_PORT;
use magentos_contracts::{MoveReport, Principal, ResourceTreeNode};
use magentos_ops::Danger;

use magentos_ops::Operation;

use super::{
    Chrome, format,
    keymap::{self, CATALOG_KEYS, CONNECTIONS_KEYS, NORMAL, Scope},
    theme::Theme,
};
use crate::core::{
    action::{Action, View},
    app::{App, Prompt, Purpose, Screen, StreamStatus, confirm_word, new_kinds},
    catalog::{self, Node},
    connect::{Authorization, Method, Stage},
    query::PlannedMove,
};

/// The top bar: where the console points, who it acts as, and liveness.
pub fn header(frame: &mut Frame, area: Rect, app: &App, chrome: &Chrome, theme: &Theme) {
    let [left, right] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(10)]).areas(area);
    let who = match app.store.me().map(|me| me.principal) {
        Some(Principal::Operator) => "operator".to_owned(),
        Some(Principal::Agent(_)) => "agent token".to_owned(),
        Some(Principal::Worker) => "worker".to_owned(),
        Some(Principal::User(user)) if user.admin => "admin".to_owned(),
        Some(Principal::User(_)) => "member".to_owned(),
        None => "…".to_owned(),
    };
    let (dot, live, style) = match &app.stream {
        StreamStatus::Live => ("●", "live".to_owned(), theme.ok),
        StreamStatus::Connecting => ("◌", "connecting".to_owned(), theme.dim),
        StreamStatus::Reconnecting(reason) => ("◌", format!("reconnecting: {reason}"), theme.warn),
        StreamStatus::Down(_) => ("✕", "live updates stopped".to_owned(), theme.danger),
    };
    let needs = app.needs().len();
    // Most important first: a narrow terminal cuts the end.
    let mut spans = vec![
        Span::styled(" MAGENTOS ", theme.badge),
        Span::styled(format!("  {dot} "), style),
        Span::styled(live, style),
    ];
    if let Some(scope) = app.scope_label() {
        spans.push(Span::styled(format!("   {scope}"), theme.accent));
    }
    if needs > 0 {
        spans.push(Span::styled(format!("   {needs} need you"), theme.warn));
    }
    if let Some(report) = app.store.report() {
        // The last week of interventions, and the fortnight's ratio.
        let week: Vec<u32> = report
            .days
            .iter()
            .rev()
            .take(7)
            .rev()
            .map(|day| day.interventions)
            .collect();
        spans.push(Span::styled(
            format!("   ◆ {}", super::report::sparkline(&week)),
            theme.mark,
        ));
        if let Some(ratio) = report.per_integrated {
            spans.push(Span::styled(format!(" {ratio:.2}/merge"), theme.dim));
        }
    }
    if !app.running.is_empty() {
        spans.push(Span::styled(
            format!("   {} running", app.running.len()),
            theme.accent,
        ));
    }
    spans.push(Span::styled(format!("   {who}  "), theme.dim));
    spans.push(Span::raw(chrome.api.clone()));
    frame.render_widget(Paragraph::new(Line::from(spans)).style(theme.bar), left);
    let clock = app.now.with_timezone(&chrono::Local).format("%H:%M:%S");
    frame.render_widget(
        Paragraph::new(format!("{clock} "))
            .right_aligned()
            .style(theme.bar),
        right,
    );
}

/// The second bar: the views by key, or where a deeper screen sits.
pub fn tabs(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let mut spans = vec![Span::raw(" ")];
    match app.screen() {
        Screen::Home(home) => {
            for view in View::ALL {
                let style = if view == home.view {
                    theme.focus
                } else {
                    theme.dim
                };
                spans.push(Span::styled(format!("{} ", view.key()), theme.dim));
                spans.push(Span::styled(format!("{}   ", view.name()), style));
            }
            spans.push(Span::styled("◆", theme.mark));
            spans.push(Span::styled(" counts as an intervention", theme.dim));
        }
        screen => {
            spans.push(Span::styled(
                format!("{} › ", app.home().view.name()),
                theme.dim,
            ));
            spans.extend(crumb(app, screen, theme));
            spans.push(Span::styled("   esc back", theme.dim));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// What a screen above the views shows, as the tab bar names it.
fn crumb(app: &App, screen: &Screen, theme: &Theme) -> Vec<Span<'static>> {
    let task = |id: magentos_contracts::TaskId| {
        let short = format::short(&id.0.to_string()).to_owned();
        match app
            .store
            .task(id)
            .map(|detail| &detail.task)
            .or_else(|| app.listed_task(id).map(|item| &item.task))
        {
            Some(task) => vec![
                Span::raw(format!("{short}  {}  ", task.title)),
                Span::styled(format!("[{}]", task.status), theme.status(&task.status)),
            ],
            None => vec![Span::raw(short)],
        }
    };
    match screen {
        Screen::Import(view) => vec![Span::raw(format!(
            "import issues into {}",
            app.repository_name(view.repository)
        ))],
        Screen::Task(view) => task(view.id),
        Screen::Attempt(view) => task(view.task),
        Screen::Lease(view) => {
            let mut spans = task(view.task);
            if let Some(lease) = app.lease_of(view.task) {
                let (text, style) = if lease.expires_at <= app.now {
                    (
                        format!("lapsed {}", format::ago(app.now, lease.expires_at)),
                        theme.danger,
                    )
                } else {
                    let since = lease.renewed_at.unwrap_or(lease.expires_at);
                    (
                        format!("silent {}", format::span(app.now - since)),
                        theme.warn,
                    )
                };
                spans.push(Span::raw(format!(
                    "  {}  ",
                    app.agent_name(lease.holder_id)
                )));
                spans.push(Span::styled(text, style));
            }
            spans
        }
        Screen::Change(view) => vec![Span::raw(format!(
            "{} › change {}",
            format::short(&view.task.0.to_string()),
            format::short(&view.id.0.to_string())
        ))],
        Screen::Help => vec![Span::raw("Help")],
        Screen::Home(_) => Vec::new(),
    }
}

/// The bottom bar: the latest message, or the keys that matter here.
pub fn footer(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let line = match &app.toast {
        Some(toast) => Line::styled(
            format!(" {}", toast.text),
            if toast.error { theme.danger } else { theme.ok },
        ),
        None => hints(app, theme),
    };
    frame.render_widget(Paragraph::new(line).style(theme.bar), area);
}

fn hints(app: &App, theme: &Theme) -> Line<'static> {
    // The keys worth a reminder on each screen; help lists them all.
    let (place, shown): (Scope, &[Action]) = match app.screen() {
        Screen::Home(home) if matches!(home.view, View::Catalog | View::Connections) => {
            let first = if home.view == View::Catalog {
                CATALOG_KEYS
            } else {
                CONNECTIONS_KEYS
            };
            let mut spans = vec![Span::raw(" ")];
            let reminders = NORMAL.iter().filter(|binding| {
                matches!(
                    binding.action,
                    Action::Palette | Action::Help | Action::Quit
                ) && !binding.keys.is_empty()
            });
            for binding in first.iter().chain(reminders) {
                spans.push(Span::styled(format!(" {} ", binding.keys), theme.badge));
                spans.push(Span::styled(format!(" {}  ", binding.help), theme.dim));
            }
            return Line::from(spans);
        }
        Screen::Home(home) if home.view == View::Report => (
            Scope::Home,
            &[
                Action::Open,
                Action::Requeue,
                Action::Refresh,
                Action::Palette,
                Action::Help,
                Action::Quit,
            ],
        ),
        Screen::Home(home) if home.view == View::Analytics => (
            Scope::Home,
            &[Action::Refresh, Action::Palette, Action::Help, Action::Quit],
        ),
        Screen::Home(home) if home.view == View::Graph => (
            Scope::Home,
            &[
                Action::Open,
                Action::Requeue,
                Action::Palette,
                Action::Help,
                Action::Quit,
            ],
        ),
        Screen::Home(home) if home.view == View::Queues => (
            Scope::Home,
            &[
                Action::Open,
                Action::Approve,
                Action::Reject,
                Action::Palette,
                Action::Help,
                Action::Quit,
            ],
        ),
        Screen::Home(_) => (
            Scope::Home,
            &[
                Action::Open,
                Action::NextPane,
                Action::Approve,
                Action::Requeue,
                Action::Release,
                Action::Wait,
                Action::Delete,
                Action::Filter,
                Action::Palette,
                Action::Help,
                Action::Quit,
            ],
        ),
        Screen::Lease(_) => (
            Scope::Lease,
            &[
                Action::Back,
                Action::Release,
                Action::Wait,
                Action::DisableAgent,
                Action::FullLog,
                Action::Copy,
                Action::Help,
            ],
        ),
        Screen::Task(_) => (
            Scope::Task,
            &[
                Action::Back,
                Action::NextPane,
                Action::Open,
                Action::Release,
                Action::Tag,
                Action::Copy,
                Action::Palette,
                Action::Help,
            ],
        ),
        Screen::Change(_) => (
            Scope::Change,
            &[
                Action::Back,
                Action::Approve,
                Action::Reject,
                Action::NextFile,
                Action::NextHunk,
                Action::WideDiff,
                Action::NextPane,
                Action::CopyCheckout,
                Action::Help,
            ],
        ),
        Screen::Help => return Line::styled(" esc back   q quit", theme.dim),
        Screen::Attempt(_) => {
            return Line::styled(
                " m message the agent   R release the lease   j k scroll   esc back",
                theme.dim,
            );
        }
        Screen::Import(_) => {
            return Line::styled(
                " ⏎ make a task of the issue   j k move   y copy its id   esc back",
                theme.dim,
            );
        }
    };
    let mut spans = vec![Span::raw(" ")];
    for binding in NORMAL.iter().filter(|binding| {
        !binding.keys.is_empty() && shown.contains(&binding.action) && binding.scope.covers(place)
    }) {
        spans.push(Span::styled(format!(" {} ", binding.keys), theme.badge));
        spans.push(Span::styled(format!(" {}", binding.help), theme.dim));
        if keymap::intervenes(binding.action) {
            spans.push(Span::styled(" ◆", theme.mark));
        }
        spans.push(Span::raw("  "));
    }
    Line::from(spans)
}

/// The open prompt, drawn over the screen.
pub fn prompt(frame: &mut Frame, prompt: &Prompt, app: &App, theme: &Theme) {
    let (title, lines) = match prompt {
        Prompt::Confirm {
            operation,
            key,
            typed,
        } => {
            let spec = operation.spec();
            let ask = match spec.danger {
                Danger::Destructive => Line::from(vec![
                    Span::raw("This cannot be undone. Type "),
                    Span::styled(confirm_word(operation), theme.danger),
                    Span::raw(" and press enter: "),
                    Span::styled(typed.clone(), theme.accent),
                    Span::styled("▏", theme.accent),
                ]),
                Danger::Confirm | Danger::Safe => {
                    let mut keys = vec![Span::styled(" y ", theme.badge), Span::raw(" confirm   ")];
                    if matches!(&**operation, Operation::ReleaseTask { .. }) {
                        keys.extend([
                            Span::styled(" w ", theme.badge),
                            Span::raw(" wait instead   "),
                        ]);
                    }
                    keys.extend([Span::styled(" esc ", theme.badge), Span::raw(" cancel")]);
                    Line::from(keys)
                }
            };
            let mut lines = vec![Line::raw(capitalize(&operation.to_string()))];
            if spec.intervention {
                lines.push(Line::from(vec![
                    Span::styled("◆ ", theme.mark),
                    Span::styled("counts as an intervention", theme.dim),
                ]));
            }
            lines.push(Line::raw(""));
            lines.extend(consequences(operation, app, theme));
            lines.extend([Line::raw(""), ask, Line::raw("")]);
            // A move or delete shows the command it would run, `--force`
            // included once the preview says it detaches something.
            let resolved = app
                .resolved(operation)
                .unwrap_or_else(|_| (**operation).clone());
            if let Some(command) = resolved.command() {
                // Wrapped here so the box is tall enough for every row.
                let width = usize::from(frame.area().width.min(PROMPT_WIDTH).saturating_sub(2));
                lines.extend(
                    format::wrap(&format!("$ {command}"), width)
                        .into_iter()
                        .map(|row| Line::styled(row, theme.dim)),
                );
            }
            lines.push(Line::styled(format!("key {key}"), theme.dim));
            (spec.title, lines)
        }
        Prompt::Authorize(authorization) => authorize(frame, authorization, app, theme),
        Prompt::Input { purpose, text } => {
            let kinds: String;
            let (title, help) = match purpose {
                Purpose::NewChild(parent) => {
                    kinds = new_kinds(*parent)
                        .iter()
                        .map(|kind| match *kind {
                            "repository" => "repository <name> <remote-url> [branch]".to_owned(),
                            "user" => "user <email> <name>".to_owned(),
                            kind => format!("{kind} <name>"),
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    ("New", kinds.as_str())
                }
                Purpose::Rename(_) => (
                    "Rename",
                    "the new name; organisations, users, and siblings keep names unique",
                ),
                Purpose::Edit(Node::Project(_)) => {
                    ("Edit project", "lease=<seconds>, from 60 to 1800")
                }
                Purpose::Edit(_) => (
                    "Edit repository",
                    "remote=<url> ref=<branch> approvals=<n> merge=merge|squash|rebase; change what you need",
                ),
                Purpose::Move(Node::Group(_)) => (
                    "Move group",
                    "a group of its organisation, by name or ID prefix, or top",
                ),
                Purpose::Move(Node::Project(_)) => (
                    "Move project",
                    "an organisation or user, by name or ID prefix; org <name> or user <name> when both match",
                ),
                Purpose::Move(_) => ("Move repository", "a project, by name or ID prefix"),
                Purpose::Connect(Method::Device, _) => (
                    "Connect GitHub by code",
                    "the connection's name, then optionally in <org, user, or project>; a code to type on github.com comes next",
                ),
                Purpose::Connect(Method::Browser, _) => (
                    "Connect GitHub in the browser",
                    "the connection's name, then optionally in <org, user, or project>; this machine's browser opens next",
                ),
                Purpose::Filter => (
                    "Filter tasks",
                    "words in the title or ID, status:failed, tag:team=payments; empty clears",
                ),
                Purpose::SetTag(_) => ("Set tag", "key or key=value"),
                Purpose::RemoveTag(_) => ("Remove tag", "tag key"),
                Purpose::Approve(_) => (
                    "Approve change",
                    "a note for the record, such as what you checked; enter to continue, empty for none",
                ),
                Purpose::Reject(_) => (
                    "Reject change",
                    "what is wrong, for the agent's next attempt; enter to continue, empty for none",
                ),
                Purpose::NewTask(_) => (
                    "New task",
                    "a concise title for the work; enter to continue, where it starts is shown next",
                ),
                Purpose::Message(..) => (
                    "Message the agent",
                    "text for the model, delivered as soon as its harness takes it",
                ),
                Purpose::Command => (
                    "Command",
                    "home, tasks, changes, agents, log, report, queues, graph, catalog, connections, connect [<name> [in <owner>]], connect-browser, task <id>, project <name>, repo <name>, all, filter <text>, tag <k=v>, untag <k>, depend <id>, undepend <id>, new, import, release, wait, disable, approve, reject, requeue, send, drain, resume, delete, refresh, retry, reconnect, help, quit; tab completes",
                ),
            };
            let lines = vec![
                Line::from(vec![
                    Span::styled("› ", theme.accent),
                    Span::raw(text.clone()),
                    Span::styled("▏", theme.accent),
                ]),
                Line::raw(""),
                Line::styled(help.to_owned(), theme.dim),
            ];
            (title, lines)
        }
    };
    let area = centered(frame.area(), PROMPT_WIDTH, lines.len() as u16 + 2);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(format!(" {title} "))
        .border_style(theme.focus);
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        area,
    );
}

/// Widest a prompt gets.
const PROMPT_WIDTH: u16 = 100;

/// The authorization dialog: what to do at the provider, how long is left,
/// and the keys that help.
fn authorize(
    frame: &Frame,
    authorization: &Authorization,
    app: &App,
    theme: &Theme,
) -> (&'static str, Vec<Line<'static>>) {
    let width = usize::from(frame.area().width.min(PROMPT_WIDTH).saturating_sub(2));
    let whose = app.store.catalog().map_or_else(
        || "…".to_owned(),
        |catalog| catalog.owner_name(&authorization.owner),
    );
    let keys = |pairs: &[(&str, &str)]| {
        Line::from(
            pairs
                .iter()
                .flat_map(|(key, what)| {
                    [
                        Span::styled(format!(" {key} "), theme.badge),
                        Span::raw(format!(" {what}   ")),
                    ]
                })
                .collect::<Vec<_>>(),
        )
    };
    let wrapped = |text: &str, style| {
        format::wrap(text, width)
            .into_iter()
            .map(move |row| Line::styled(row, style))
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                authorization.name.clone(),
                theme.text.add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  for {whose}"), theme.dim),
        ]),
        Line::raw(""),
    ];
    match &authorization.stage {
        Stage::Starting => lines.push(Line::styled(
            match authorization.method {
                Method::Device => "asking the API for a code…".to_owned(),
                Method::Browser => format!(
                    "listening on 127.0.0.1:{DEFAULT_CALLBACK_PORT} and asking the API for GitHub's page…"
                ),
            },
            theme.dim,
        )),
        Stage::Device {
            user_code,
            verification_uri,
            expires_at,
            interval,
            ..
        } => {
            lines.extend(wrapped(
                &format!("Open {verification_uri} on any device and enter this code:"),
                theme.text,
            ));
            lines.extend([
                Line::raw(""),
                Line::styled(
                    format!("    {user_code}"),
                    theme.accent.add_modifier(Modifier::BOLD),
                ),
                Line::raw(""),
                Line::styled(
                    format!(
                        "copied to the clipboard · waiting for GitHub, asking every {interval}s · expires in {}",
                        format::countdown(*expires_at - app.now)
                    ),
                    theme.dim,
                ),
                Line::raw(""),
                keys(&[("o", "open the page"), ("y", "copy the code"), ("esc", "stop")]),
            ]);
        }
        Stage::Browser {
            authorization_url,
            expires_at,
        } => {
            lines.extend(wrapped(
                &format!(
                    "Agree in the browser that opened; GitHub sends it back to 127.0.0.1:{DEFAULT_CALLBACK_PORT}. If none opened, open this page on this machine:"
                ),
                theme.text,
            ));
            lines.push(Line::raw(""));
            lines.extend(wrapped(authorization_url.as_str(), theme.dim));
            lines.extend([
                Line::raw(""),
                Line::styled(
                    format!(
                        "waiting for the browser · gives up in {}",
                        format::countdown(*expires_at - app.now)
                    ),
                    theme.dim,
                ),
                Line::raw(""),
                keys(&[("o", "open it again"), ("y", "copy the page"), ("esc", "stop")]),
            ]);
        }
        Stage::Failed(reason) => {
            lines.extend(wrapped(reason, theme.danger));
            lines.extend([
                Line::raw(""),
                keys(&[("r", "start again"), ("esc", "close")]),
            ]);
        }
    }
    let title = match authorization.method {
        Method::Device => "Connect GitHub by code",
        Method::Browser => "Connect GitHub in the browser",
    };
    (title, lines)
}

/// What running `operation` changes, said before the operator confirms.
fn consequences(operation: &Operation, app: &App, theme: &Theme) -> Vec<Line<'static>> {
    let label = |text: &str| Span::styled(format!("{text:<10}"), theme.dim);
    match operation {
        Operation::ReleaseTask {
            task_id,
            lease_epoch,
        } => {
            let holder = app
                .lease_of(*task_id)
                .map(|lease| (app.agent_name(lease.holder_id), lease.expires_at));
            let attempts = app
                .listed_task(*task_id)
                .map(|item| {
                    format!(
                        " · attempt {}/{} stays used",
                        item.task.attempts, item.task.max_attempts
                    )
                })
                .unwrap_or_default();
            let mut lines = Vec::new();
            if let Some((_, expires_at)) = &holder
                && *expires_at > app.now
            {
                lines.push(Line::from(vec![
                    Span::raw("Or wait: the lease lapses at "),
                    Span::styled(format::clock(*expires_at), theme.warn),
                    Span::raw(format!(
                        ", in {}. Any agent can then claim it, at no cost.",
                        format::countdown(*expires_at - app.now)
                    )),
                ]));
            }
            let holder = holder.map_or_else(|| "the holder".to_owned(), |(name, _)| name);
            lines.extend([
                Line::from(vec![
                    label("task"),
                    Span::raw(format!("→ ready now{attempts}")),
                ]),
                Line::from(vec![
                    label("holder"),
                    Span::raw(format!(
                        "{holder}'s next call with epoch {lease_epoch} → 409 STALE_LEASE"
                    )),
                ]),
                Line::from(vec![
                    label("work"),
                    Span::raw("its branch and proposed changes are kept"),
                ]),
            ]);
            lines
        }
        Operation::DisableAgent { agent_id } => vec![
            Line::from(vec![
                label("tokens"),
                Span::raw(format!(
                    "every token of {} stops working at once",
                    app.agent_name(*agent_id)
                )),
            ]),
            Line::from(vec![
                label("leases"),
                Span::raw("stay until they lapse; release them to free the tasks sooner"),
            ]),
        ],
        Operation::CommandAgent { agent_id, .. } => vec![Line::from(vec![
            label("agent"),
            Span::raw(app.agent_name(*agent_id)),
        ])],
        Operation::ControlAttempt { request, .. } => vec![Line::from(vec![
            label("control"),
            Span::raw(format!("{:?}", request.command)),
        ])],
        Operation::SendMessage { body, .. } => {
            vec![Line::from(vec![label("message"), Span::raw(body.clone())])]
        }
        Operation::RequeueTask {
            task_id,
            extra_attempts,
        } => {
            let budget = app.listed_task(*task_id).map_or_else(
                || format!("{extra_attempts} more attempt"),
                |item| {
                    format!(
                        "attempt {}/{} → {}/{}",
                        item.task.attempts,
                        item.task.max_attempts,
                        item.task.attempts,
                        item.task.attempts + extra_attempts
                    )
                },
            );
            vec![
                Line::from(vec![
                    label("task"),
                    Span::raw(format!("→ ready now · {budget}")),
                ]),
                Line::from(vec![
                    label("lease"),
                    Span::raw("any left over ends; the next claim starts a new epoch"),
                ]),
                Line::from(vec![
                    label("work"),
                    Span::raw("its branch and earlier changes are kept"),
                ]),
            ]
        }
        Operation::CreateTask {
            repository_id,
            base_sha,
            issue,
            ..
        } => {
            let git_ref = app.store.head(*repository_id).map_or("its head", |head| {
                head.git_ref
                    .strip_prefix("refs/heads/")
                    .unwrap_or(&head.git_ref)
            });
            let mut lines = vec![
                Line::from(vec![
                    label("base"),
                    Span::raw(format!("{} @ {}", git_ref, format::short(base_sha))),
                    Span::styled(
                        format!(" of {}", app.repository_name(*repository_id)),
                        theme.dim,
                    ),
                ]),
                Line::from(vec![
                    label("task"),
                    Span::raw("→ ready: any agent of the project may claim it"),
                ]),
            ];
            if let Some(issue) = issue {
                lines.push(Line::from(vec![
                    label("issue"),
                    Span::raw(format!(
                        "mirrors {}; a second task of it is refused",
                        issue.external_id
                    )),
                ]));
            }
            lines
        }
        Operation::AddDependency {
            task_id,
            depends_on,
        } => vec![Line::from(vec![
            label("task"),
            Span::raw(format!(
                "{} waits until {} completes; agents cannot claim it before",
                format::short(&task_id.0.to_string()),
                format::short(&depends_on.0.to_string())
            )),
        ])],
        Operation::RemoveDependency { task_id, .. } => vec![Line::from(vec![
            label("task"),
            Span::raw(format!(
                "{} no longer waits on it",
                format::short(&task_id.0.to_string())
            )),
        ])],
        Operation::RetryDeadLetter { delivery_id } => {
            let dead = app
                .store
                .dead_letters()
                .iter()
                .find(|dead| dead.id == *delivery_id);
            let what = dead.map_or_else(
                || "the delivery".to_owned(),
                |dead| format!("{} to {}", dead.event_type, dead.destination),
            );
            let mut lines = vec![Line::from(vec![
                label("worker"),
                Span::raw(format!("delivers {what} again, with fresh attempts")),
            ])];
            if let Some(error) = dead.and_then(|dead| dead.last_error.as_deref()) {
                lines.push(Line::from(vec![
                    label("last"),
                    Span::styled(error.to_owned(), theme.danger),
                ]));
                lines.push(Line::styled(
                    "Fix that cause first, or it dies again.",
                    theme.dim,
                ));
            }
            lines
        }
        Operation::DeleteTask { .. } => vec![Line::from(vec![
            label("lost"),
            Span::raw("the task, its leases, changes, and tags"),
        ])],
        Operation::ApproveChange { change_id, note } => {
            let mut lines = Vec::new();
            if let Some(integration) = app.store.integration(*change_id) {
                let given = integration
                    .reviews
                    .iter()
                    .filter(|review| review.verdict == "approved")
                    .count() as u32
                    + 1;
                let required = integration.required_approvals;
                lines.push(Line::from(vec![
                    label("approvals"),
                    Span::raw(format!("{given} of {required} with yours")),
                ]));
                let target = integration
                    .pull_request
                    .as_ref()
                    .map_or("the target branch", |pull| pull.target_branch.as_str());
                let merge = if given < required {
                    format!("it still needs {} more", required - given)
                } else if integration.status == "validated" {
                    format!(
                        "the worker merges it into {target} by {} at once",
                        integration.merge_method
                    )
                } else {
                    format!("the worker merges it into {target} once its checks pass")
                };
                lines.push(Line::from(vec![label("merge"), Span::raw(merge)]));
            }
            lines.push(Line::from(vec![
                label("pinned"),
                Span::raw("to the result commit: a branch that moves is not merged"),
            ]));
            lines.push(note_line(note.as_deref(), theme));
            lines
        }
        Operation::RejectChange { change_id, note } => {
            let next = app
                .change_task(*change_id)
                .and_then(|task| app.listed_task(task))
                .map_or_else(
                    || "back to ready while it has attempts left".to_owned(),
                    |item| {
                        if item.task.attempts < item.task.max_attempts {
                            format!(
                                "→ ready, attempt {}/{} used",
                                item.task.attempts, item.task.max_attempts
                            )
                        } else {
                            "→ failed: no attempts left".to_owned()
                        }
                    },
                );
            vec![
                Line::from(vec![label("change"), Span::raw("→ rejected, for good")]),
                Line::from(vec![label("task"), Span::raw(next)]),
                Line::from(vec![
                    label("pull"),
                    Span::raw("its pull request stays open on the host for you to close"),
                ]),
                note_line(note.as_deref(), theme),
            ]
        }
        Operation::SetSecret { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("the tasks of the scope receive the new value from their next fetch"),
        ])],
        Operation::DeleteSecret { .. } => vec![Line::from(vec![
            label("value"),
            Span::raw("every version is deleted; runners keep what they already read"),
        ])],
        Operation::SetVariable { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("the tasks of the scope receive the new value from their next fetch"),
        ])],
        Operation::DeleteVariable { .. } => vec![Line::from(vec![
            label("variable"),
            Span::raw("runners keep what they already read"),
        ])],
        Operation::PutEnvironment { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("what they may read of it changes with their next fetch"),
        ])],
        Operation::ApproveEnvironmentChange { .. } => vec![Line::from(vec![
            label("applies"),
            Span::raw("the edit the agent proposed, as a new revision of the environment"),
        ])],
        Operation::RejectEnvironmentChange { .. } => vec![Line::from(vec![
            label("effect"),
            Span::raw("nothing is applied; the agent is not told why"),
        ])],
        Operation::CreateSyncLink { .. } => vec![Line::from(vec![
            label("effect"),
            Span::raw("nothing moves until the link is run"),
        ])],
        Operation::DeleteSyncLink { .. } => vec![Line::from(vec![
            label("platform"),
            Span::raw("keeps what it already holds"),
        ])],
        Operation::RunSyncLink { .. } => vec![Line::from(vec![
            label("effect"),
            Span::raw("changes the destination of the link's direction; see its plan first"),
        ])],
        Operation::TrustRunnerHost { .. } => vec![Line::from(vec![
            label("secrets"),
            Span::raw("go to this host's runners, sealed to a key the host signed"),
        ])],
        Operation::SaveDocument { .. } | Operation::RollbackDocument { .. } => {
            vec![Line::from(vec![
                label("history"),
                Span::raw("adds a revision; earlier ones stay and a rollback can undo it"),
            ])]
        }
        Operation::SetDocumentStatus { .. } => vec![Line::from(vec![
            label("effect"),
            Span::raw("only an approved revision is used by what reads the document"),
        ])],
        Operation::AnswerDocumentProposal { accept, .. } => vec![Line::from(vec![
            label("proposal"),
            Span::raw(if *accept {
                "becomes a new revision of the document"
            } else {
                "is closed and changes nothing"
            }),
        ])],
        Operation::StartFlow { .. } | Operation::ApproveFlowStep { .. } => {
            vec![Line::from(vec![
                label("flow"),
                Span::raw("moves on to the next step, which makes its task"),
            ])]
        }
        Operation::SplitTask { .. } => vec![Line::from(vec![
            label("subtasks"),
            Span::raw("are created under the task, within the limits"),
        ])],
        Operation::AnswerSplitProposal { accept, .. } => vec![Line::from(vec![
            label("subtasks"),
            Span::raw(if *accept {
                "are created under the task, within the limits as they stand now"
            } else {
                "none are created; the proposal is closed"
            }),
        ])],
        Operation::MaterializeFeature { .. } => vec![Line::from(vec![
            label("tasks"),
            Span::raw("the brief's task and its subtasks are created"),
        ])],
        Operation::AnswerFeatureDecision { .. } => vec![Line::from(vec![
            label("brief"),
            Span::raw("a new revision records the choice"),
        ])],
        Operation::RollbackEnvironment { .. } => vec![Line::from(vec![
            label("restores"),
            Span::raw("its settings and variables; secrets stay as they are"),
        ])],
        Operation::DeleteEnvironment { .. } => vec![Line::from(vec![
            label("contents"),
            Span::raw("its variables and secrets go too, secret values from the vault"),
        ])],
        Operation::GrantAccess { request } => vec![Line::from(vec![
            label("grant"),
            Span::raw(format!(
                "{} applies at once, with no more reach than yours{}",
                request.capability,
                if request.ttl_seconds.is_some() {
                    ", and ends"
                } else {
                    ", until revoked"
                }
            )),
        ])],
        Operation::RevokeGrant { .. } => vec![Line::from(vec![
            label("effect"),
            Span::raw("the holder loses it on its next call"),
        ])],
        Operation::AnswerRequest { .. } => vec![Line::from(vec![
            label("agent"),
            Span::raw("an approval makes a grant that ends; the agent's next command uses it"),
        ])],
        Operation::SetKitSettings { .. } => vec![Line::from(vec![
            label("runs"),
            Span::raw("the next command of every run below this scope follows the new settings"),
        ])],
        Operation::SetDelegation { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("their requests here are accepted, or refused, from now on"),
        ])],
        Operation::SetTag { .. }
        | Operation::RemoveTag { .. }
        | Operation::Create(_)
        | Operation::Rename { .. }
        | Operation::EditTask { .. }
        | Operation::AddGroupMember { .. } => Vec::new(),
        Operation::RemoveGroupMember { .. } => vec![Line::from(vec![
            label("account"),
            Span::raw("stays; memberships of other groups stay too"),
        ])],
        Operation::DefineRole(_) | Operation::GiveRole(_) => Vec::new(),
        Operation::EditRole { .. } => vec![Line::from(vec![
            label("holders"),
            Span::raw("everyone who holds the role gets the new permissions at their next request"),
        ])],
        Operation::DeleteRole { .. } => vec![Line::from(vec![
            label("holders"),
            Span::raw("none: a role still given cannot be deleted"),
        ])],
        Operation::ApproveInstruction { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("every task of its nodes receives it, from its next claim"),
        ])],
        Operation::DeleteInstruction { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("its block leaves every prompt; a block it replaced comes back"),
        ])],
        Operation::AssignInstruction { assignment, .. } if assignment.locked => {
            vec![Line::from(vec![
                label("lock"),
                Span::raw("no project, repository, or agent may replace this block"),
            ])]
        }
        Operation::AssignInstruction { .. } => Vec::new(),
        Operation::UnassignInstruction { .. } => vec![Line::from(vec![
            label("agents"),
            Span::raw("tasks of the node stop receiving it from their next claim"),
        ])],
        Operation::TakeBackRole { .. } => vec![Line::from(vec![
            label("holder"),
            Span::raw("loses it from their next request; other roles still allow what they allow"),
        ])],
        Operation::DisableAccount { .. } => vec![Line::from(vec![
            label("sign-in"),
            Span::raw("stops for good; the history they wrote stays"),
        ])],
        Operation::EditProject {
            project_id,
            max_lease_seconds,
        } => {
            let from = app
                .store
                .catalog()
                .and_then(|catalog| catalog.project(*project_id))
                .map_or_else(
                    || "?".to_owned(),
                    |project| format!("{}s", project.max_lease_seconds),
                );
            vec![
                Line::from(vec![
                    label("lease cap"),
                    Span::raw(format!("{from} → {max_lease_seconds}s")),
                ]),
                Line::from(vec![
                    label("leases"),
                    Span::raw(
                        "the next claim or renewal gets it; granted leases keep their expiry",
                    ),
                ]),
            ]
        }
        Operation::EditRepository {
            git_remote_url,
            default_ref,
            required_approvals,
            merge_method,
            ..
        } => {
            let mut lines = Vec::new();
            let mut change = |name: &str, value: Option<String>| {
                if let Some(value) = value {
                    lines.push(Line::from(vec![
                        label(name),
                        Span::raw(format!("→ {value}")),
                    ]));
                }
            };
            change("remote", git_remote_url.as_ref().map(ToString::to_string));
            change(
                "ref",
                default_ref
                    .as_deref()
                    .map(|git_ref| catalog::branch(git_ref).to_owned()),
            );
            change(
                "approvals",
                required_approvals.map(|count| count.to_string()),
            );
            change("merge", merge_method.clone());
            lines.push(Line::styled(
                "The changes still open are integrated under the new settings too.",
                theme.dim,
            ));
            lines
        }
        Operation::MoveGroup { .. } => vec![
            Line::from(vec![
                label("groups"),
                Span::raw("its subgroups move with it"),
            ]),
            Line::from(vec![label("members"), Span::raw("stay members")]),
        ],
        Operation::MoveProject {
            project_id, owner, ..
        } => {
            let planned = PlannedMove::Project(*project_id, owner.clone());
            move_lines(
                app.store.move_preview(&planned),
                "its repositories, tasks, agents, and own connections",
                theme,
            )
        }
        Operation::MoveRepository {
            repository_id,
            project_id,
            ..
        } => {
            let planned = PlannedMove::Repository(*repository_id, *project_id);
            move_lines(
                app.store.move_preview(&planned),
                "its tasks, with their changes and history",
                theme,
            )
        }
        Operation::Delete { resource, id, .. } => match app.store.tree(*resource, *id) {
            None => vec![Line::styled("reading what it owns…", theme.dim)],
            Some(tree) if tree.children.is_empty() => vec![Line::from(vec![
                label("lost"),
                Span::raw(format!(
                    "the {}; it owns nothing",
                    resource.aggregate_type()
                )),
            ])],
            Some(tree) => {
                let mut counts = BTreeMap::new();
                count(tree, &mut counts);
                let owned = counts
                    .iter()
                    .map(|(kind, count)| {
                        format!("{count} {kind}{}", if *count == 1 { "" } else { "s" })
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut lines = vec![Line::from(vec![
                    label("lost"),
                    Span::styled(
                        format!("the {} and all it owns: {owned}", resource.aggregate_type()),
                        theme.danger,
                    ),
                ])];
                for child in tree.children.iter().take(MOST_LISTED) {
                    lines.push(Line::styled(
                        format!(
                            "          {} {}",
                            child.resource.aggregate_type(),
                            child.name
                        ),
                        theme.dim,
                    ));
                }
                if tree.children.len() > MOST_LISTED {
                    lines.push(Line::styled(
                        format!("          and {} more", tree.children.len() - MOST_LISTED),
                        theme.dim,
                    ));
                }
                lines
            }
        },
    }
}

/// Most detached references or owned resources a dialog lists.
const MOST_LISTED: usize = 6;

/// What a move carries along and what it would detach or be blocked by.
fn move_lines(preview: Option<&MoveReport>, carried: &str, theme: &Theme) -> Vec<Line<'static>> {
    let label = |text: &str| Span::styled(format!("{text:<10}"), theme.dim);
    let Some(preview) = preview else {
        return vec![Line::styled(
            "reading what the move would detach…",
            theme.dim,
        )];
    };
    let mut lines = vec![Line::from(vec![
        label("moves"),
        Span::raw(carried.to_owned()),
    ])];
    for blocker in &preview.blockers {
        lines.push(Line::from(vec![
            label("blocked"),
            Span::styled(blocker.clone(), theme.danger),
        ]));
    }
    if preview.detached.is_empty() {
        lines.push(Line::from(vec![
            label("detaches"),
            Span::styled("nothing: all it uses is usable there", theme.ok),
        ]));
    }
    for (index, detached) in preview.detached.iter().take(MOST_LISTED).enumerate() {
        lines.push(Line::from(vec![
            label(if index == 0 { "detaches" } else { "" }),
            Span::styled(
                format!(
                    "{} {} loses {}",
                    detached.resource.aggregate_type(),
                    detached.name,
                    detached.loses
                ),
                theme.warn,
            ),
        ]));
    }
    if preview.detached.len() > MOST_LISTED {
        lines.push(Line::styled(
            format!(
                "          and {} more",
                preview.detached.len() - MOST_LISTED
            ),
            theme.warn,
        ));
    }
    lines
}

/// How many resources of each kind sit below `node`.
fn count(node: &ResourceTreeNode, counts: &mut BTreeMap<&'static str, usize>) {
    for child in &node.children {
        *counts.entry(child.resource.aggregate_type()).or_default() += 1;
        count(child, counts);
    }
}

fn note_line(note: Option<&str>, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{:<10}", "note"), theme.dim),
        match note {
            Some(note) => Span::raw(note.to_owned()),
            None => Span::styled("none", theme.dim),
        },
    ])
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A box of at most `width` by `height` in the middle of `area`.
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [row] = Layout::vertical([Constraint::Length(height.min(area.height))])
        .flex(Flex::Center)
        .areas(area);
    let [cell] = Layout::horizontal([Constraint::Length(width.min(area.width))])
        .flex(Flex::Center)
        .areas(row);
    cell
}
