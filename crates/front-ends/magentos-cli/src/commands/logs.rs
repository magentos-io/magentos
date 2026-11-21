//! `magentos logs` implementations.

mod watch;

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use uuid::Uuid;

use crate::{
    client::ApiClient,
    commands::get::{Resource, append_string, append_uuid},
    error::CliError,
};

/// Change log reads for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List every recorded modification, newest first.
    List(Filters),
    /// List the history of one resource, including after its deletion.
    Resource(ResourceArgs),
    /// Show one entry with its before and after states and its delta.
    Show(ShowArgs),
    /// Print each new commit as one JSON line as it happens, until interrupted.
    Watch(watch::Args),
}

impl Command {
    /// Runs one change log read.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List(filters) => list(client, "logs".to_owned(), filters).await,
            Self::Resource(args) => {
                let path = format!("logs/{}/{}", args.resource.singular(), args.id);
                list(client, path, args.filters).await
            }
            Self::Show(args) => {
                let url = client.versioned_endpoint(&format!("logs/{}", args.id))?;
                let response = client.http().get(url).send().await?;
                client.print_response(response).await
            }
            Self::Watch(args) => watch::run(client, args).await,
        }
    }
}

/// What a change did to its row.
#[derive(Clone, Copy, ValueEnum)]
enum Change {
    /// The row was created.
    Insert,
    /// The row was modified.
    Update,
    /// The row was removed.
    Delete,
}

impl Change {
    fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "insert",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

/// Filters shared by change log lists.
#[derive(ClapArgs)]
pub(crate) struct Filters {
    /// Restrict to changes of one table, such as `tasks`.
    #[arg(long)]
    table: Option<String>,
    /// Restrict to one kind of change.
    #[arg(long)]
    change: Option<Change>,
    /// Restrict to changes caused by one command, such as `tasks.claim`.
    #[arg(long)]
    operation: Option<String>,
    /// Restrict to changes by one actor: an agent, or a signed-in user.
    #[arg(long)]
    actor: Option<Uuid>,
    /// Restrict to changes caused by one request.
    #[arg(long)]
    request_id: Option<String>,
    /// Restrict to changes at or after this RFC 3339 time.
    #[arg(long)]
    since: Option<String>,
    /// Restrict to changes before this RFC 3339 time.
    #[arg(long)]
    until: Option<String>,
    /// Continue from a previous page's `next_before`.
    #[arg(long)]
    before: Option<i64>,
    /// Maximum number of entries to return.
    #[arg(long)]
    limit: Option<u32>,
}

/// The resource whose history to read.
#[derive(ClapArgs)]
pub(crate) struct ResourceArgs {
    /// Resource type.
    resource: Resource,
    /// Stable resource ID.
    id: Uuid,
    #[command(flatten)]
    filters: Filters,
}

/// The entry to show.
#[derive(ClapArgs)]
pub(crate) struct ShowArgs {
    /// Change log entry ID.
    id: i64,
}

async fn list(client: &ApiClient, path: String, filters: Filters) -> Result<(), CliError> {
    let mut url = client.versioned_endpoint(&path)?;
    append_string(&mut url, "table", filters.table.as_deref());
    append_string(&mut url, "change", filters.change.map(Change::as_str));
    append_string(&mut url, "operation", filters.operation.as_deref());
    append_uuid(&mut url, "actor", filters.actor);
    append_string(&mut url, "request_id", filters.request_id.as_deref());
    append_string(&mut url, "since", filters.since.as_deref());
    append_string(&mut url, "until", filters.until.as_deref());
    append_string(
        &mut url,
        "before",
        filters.before.map(|id| id.to_string()).as_deref(),
    );
    append_string(
        &mut url,
        "limit",
        filters.limit.map(|limit| limit.to_string()).as_deref(),
    );
    let response = client.http().get(url).send().await?;
    client.print_response(response).await
}
