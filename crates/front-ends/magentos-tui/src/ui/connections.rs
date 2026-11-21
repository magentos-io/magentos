//! The provider accounts Magentos reads and pushes through: who owns each,
//! whether it still works, and which repositories use it.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
};

use magentos_contracts::{ConnectionAuthMethod, ConnectionResponse};

use super::{format, theme::Theme};
use crate::core::{
    app::{App, Home, Pane},
    catalog::Catalog,
    query::Query,
};

/// Narrower than this, the details go under the list.
const SIDE_BY_SIDE: u16 = 110;
/// Rows the details take under the list, borders included.
const DETAIL_ROWS: u16 = 13;

pub fn render(frame: &mut Frame, area: Rect, app: &App, home: &Home, theme: &Theme) {
    let focused = home.pane == Pane::Connections;
    let Some(catalog) = app.store.catalog() else {
        let text = match app.store.error(&Query::Catalog) {
            Some(error) => Line::styled(error.to_string(), theme.danger),
            None => Line::styled("loading…", theme.dim),
        };
        frame.render_widget(
            Paragraph::new(text).block(super::home::pane("Connections".to_owned(), focused, theme)),
            area,
        );
        return;
    };
    let connections = catalog.connections_by_name();
    let mut title = format!("Connections  {}", connections.len());
    if app.store.is_loading(&Query::Catalog) {
        title.push_str("  loading…");
    }
    let block = super::home::pane(title, focused, theme).title_bottom(Line::styled(
        " c connect GitHub by code · C in the browser ",
        theme.dim,
    ));
    if connections.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled(
                "no connection yet; c connects GitHub with a code to type on github.com, C in this machine's browser",
                theme.dim,
            ))
            .wrap(Wrap { trim: true })
            .block(block),
            area,
        );
        return;
    }
    let (list, detail) = if area.width >= SIDE_BY_SIDE {
        let [list, detail] =
            Layout::horizontal([Constraint::Fill(3), Constraint::Fill(2)]).areas(area);
        (list, detail)
    } else {
        let [list, detail] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(DETAIL_ROWS)]).areas(area);
        (list, detail)
    };
    let selected = home
        .connections
        .index(connections.iter().map(|connection| connection.id));
    let table = Table::new(
        connections.iter().map(|connection| {
            Row::new([
                Cell::from(Span::styled(connection.name.clone(), theme.text)),
                Cell::from(Span::styled(
                    connection.provider.as_str().to_owned(),
                    theme.dim,
                )),
                Cell::from(Span::styled(
                    catalog.owner_name(&connection.owner),
                    theme.dim,
                )),
                Cell::from(Span::styled(
                    connection.status.clone(),
                    status_style(&connection.status, theme),
                )),
            ])
        }),
        [
            Constraint::Fill(2),
            Constraint::Length(8),
            Constraint::Fill(2),
            Constraint::Length(18),
        ],
    )
    .row_highlight_style(if focused { theme.selected } else { theme.text })
    .block(block);
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, list, &mut state);
    if let Some(connection) = connections.get(selected) {
        details(frame, detail, app, catalog, connection, theme);
    }
}

/// Everything about one connection except its credential, which no client
/// ever reads.
fn details(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    catalog: &Catalog,
    connection: &ConnectionResponse,
    theme: &Theme,
) {
    let field = |label: &str, value: String, style: Style| {
        Line::from(vec![
            Span::styled(format!("{label:<10}"), theme.dim),
            Span::styled(value, style),
        ])
    };
    let mut lines = vec![
        field(
            "status",
            connection.status.clone(),
            status_style(&connection.status, theme),
        ),
        field("owner", catalog.owner_name(&connection.owner), theme.text),
        field(
            "provider",
            format!(
                "{} · {}",
                connection.provider.as_str(),
                auth_method(&connection.auth_method)
            ),
            theme.text,
        ),
        field(
            "created",
            format::ago(app.now, connection.created_at),
            theme.text,
        ),
        field("id", connection.id.0.to_string(), theme.dim),
    ];
    if connection
        .provider_config
        .as_object()
        .is_some_and(|config| !config.is_empty())
    {
        lines.push(field(
            "config",
            connection.provider_config.to_string(),
            theme.dim,
        ));
    }
    let repositories = catalog.repositories_via(connection.id);
    lines.push(Line::raw(""));
    if repositories.is_empty() {
        lines.push(Line::styled("no repository reads through it", theme.dim));
    } else {
        lines.push(Line::styled("repositories", theme.dim));
        lines.extend(
            repositories
                .iter()
                .map(|repository| Line::raw(format!("  ⎇ {}", repository.name))),
        );
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        "r rename · X delete · y copy its id",
        theme.dim,
    ));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(super::home::pane(connection.name.clone(), false, theme)),
        area,
    );
}

fn status_style(status: &str, theme: &Theme) -> Style {
    match status {
        "active" => theme.ok,
        "reconnect_required" => theme.warn,
        _ => theme.danger,
    }
}

fn auth_method(method: &ConnectionAuthMethod) -> &'static str {
    match method {
        ConnectionAuthMethod::OAuth => "oauth",
        ConnectionAuthMethod::PersonalAccessToken => "personal access token",
        ConnectionAuthMethod::Public => "public",
        ConnectionAuthMethod::HttpsToken => "https token",
        ConnectionAuthMethod::SshKey => "ssh key",
    }
}
