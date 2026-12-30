//! Task commands.

pub(crate) mod claim;
pub(crate) mod control;
pub(crate) mod create;
pub(crate) mod depend;
pub(crate) mod get;
pub(crate) mod list;
pub(crate) mod next;
pub(crate) mod release;
pub(crate) mod renew;
pub(crate) mod requeue;
pub(crate) mod send;
pub(crate) mod tail;
pub(crate) mod update;

use std::{
    io::{self, Read},
    path::PathBuf,
};

use clap::{Args, Subcommand};

use crate::{client::ApiClient, error::CliError};

/// Where a task's full description comes from: inline, or from a file.
#[derive(Args)]
pub(crate) struct DescriptionArgs {
    /// What to do, in full; the agent reads it with the task.
    #[arg(long, conflicts_with = "description_file")]
    description: Option<String>,
    /// Read the description from this file, or from standard input with `-`.
    #[arg(long)]
    description_file: Option<PathBuf>,
}

impl DescriptionArgs {
    /// The description given, if any.
    pub(crate) fn read(self) -> Result<Option<String>, CliError> {
        match (self.description, self.description_file) {
            (Some(text), _) => Ok(Some(text)),
            (None, Some(path)) if path.as_os_str() == "-" => {
                let mut text = String::new();
                io::stdin().read_to_string(&mut text)?;
                Ok(Some(text))
            }
            (None, Some(path)) => Ok(Some(std::fs::read_to_string(path)?)),
            (None, None) => Ok(None),
        }
    }
}

/// Task operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a task.
    Create(Box<create::Args>),
    /// Change a task's title, description, or priority (operator token required).
    Update(update::Args),
    /// Read a task with its repository, owner, Git connection, lease, and the
    /// history of its changes.
    Get(get::Args),
    /// List tasks.
    List(list::Args),
    /// Claim the best eligible task of the agent's project: highest
    /// priority, then oldest (agent token required).
    Next(next::Args),
    /// Follow the output of a task's agent as it works.
    Tail(tail::Args),
    /// Tell the agent working on a task something.
    Send(send::Args),
    /// Pause, resume, approve a gate of, or edit the loop of an attempt.
    Control(control::Args),
    /// Acquire a task lease.
    Claim(claim::Args),
    /// Extend a task lease.
    Renew(renew::Args),
    /// Give a claimed task back.
    Release(release::Args),
    /// Send a failed or blocked task back to the queue with more attempts
    /// (operator token required).
    Requeue(requeue::Args),
    /// Make a task wait until another of its project completes; agents
    /// cannot claim it before (operator token required).
    Depend(depend::Args),
    /// Stop a task waiting on another (operator token required).
    Undepend(depend::Args),
    /// List which tasks wait on which (operator token required).
    Dependencies(depend::ListArgs),
}

impl Command {
    /// Runs one task operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create::run(client, *args).await,
            Self::Update(args) => update::run(client, args).await,
            Self::Get(args) => get::run(client, args).await,
            Self::List(args) => list::run(client, args).await,
            Self::Next(args) => next::run(client, args).await,
            Self::Tail(args) => tail::run(client, args).await,
            Self::Send(args) => send::run(client, args).await,
            Self::Control(args) => control::run(client, args).await,
            Self::Claim(args) => claim::run(client, args).await,
            Self::Renew(args) => renew::run(client, args).await,
            Self::Release(args) => release::run(client, args).await,
            Self::Requeue(args) => requeue::run(client, args).await,
            Self::Depend(args) => depend::run(client, args, false).await,
            Self::Undepend(args) => depend::run(client, args, true).await,
            Self::Dependencies(args) => depend::list(client, args).await,
        }
    }
}
