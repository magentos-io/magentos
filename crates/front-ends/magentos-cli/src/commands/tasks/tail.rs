//! `magentos tasks tail`: follows the output of a task's attempts.

use std::io::{self, Write};

use clap::Args as ClapArgs;
use magentos_client::{ChangeLogStream, StreamItem};
use magentos_contracts::{AttemptOutputPage, AttemptOutputQuery, OutputSource, TaskId};
use serde::Serialize;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// What to follow.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// The task.
    #[arg(long)]
    task_id: Uuid,
    /// Only the attempt with this lease epoch; otherwise the latest, then
    /// each later one.
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..))]
    epoch: Option<i64>,
}

/// Prints each line as it arrives until interrupted.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let stream = client.api().attempt_output_stream(
        TaskId(args.task_id),
        AttemptOutputQuery {
            epoch: args.epoch,
            ..AttemptOutputQuery::default()
        },
    );
    follow(stream, render).await
}

/// One line of output per line of a page, marked by where it came from.
fn render(data: &str) -> Result<String, serde_json::Error> {
    let page: AttemptOutputPage = serde_json::from_str(data)?;
    Ok(page
        .lines
        .iter()
        .map(|line| {
            let mark = match line.source {
                OutputSource::Harness => ' ',
                OutputSource::Check => '?',
                OutputSource::Runner => '*',
            };
            // An agent's output must not drive the viewer's terminal.
            let text: String = line
                .text
                .chars()
                .filter(|character| *character == '\t' || !character.is_control())
                .collect();
            format!("e{} {mark} {text}\n", page.lease_epoch)
        })
        .collect())
}

/// Writes what `render` makes of each event of `stream`, reconnecting after a
/// dropped connection.
pub(crate) async fn follow<Q: Serialize>(
    mut stream: ChangeLogStream<Q>,
    render: impl Fn(&str) -> Result<String, serde_json::Error>,
) -> Result<(), CliError> {
    let mut out = io::stdout();
    loop {
        match stream.next().await? {
            // The API ends these streams now and then to check access again.
            StreamItem::Connected | StreamItem::Lost { .. } => {}
            StreamItem::Commit(event) => {
                let text = render(&event.data)
                    .map_err(|error| CliError::Context(format!("unreadable event: {error}")))?;
                match write!(out, "{text}").and_then(|()| out.flush()) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
                    Err(error) => return Err(error.into()),
                }
            }
            StreamItem::Retrying { error, retry_in } => {
                eprintln!("magentos: {error}; retrying in {}s", retry_in.as_secs());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn escape_sequences_do_not_reach_the_terminal() {
        let page = r#"{"lease_epoch":2,"next":1,"lines":[{"seq":1,"source":"harness",
            "text":"\u001b[2Jhi","at":"2026-01-01T00:00:00Z"}]}"#;

        assert_eq!(render(page).unwrap(), "e2   [2Jhi\n");
    }
}
