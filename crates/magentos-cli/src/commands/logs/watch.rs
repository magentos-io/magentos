//! `magentos logs watch`: follows the change log stream as commits happen.

use std::{
    io::{self, Write},
    time::Duration,
};

use clap::Args as ClapArgs;
use magentos_contracts::{CHANGE_LOG_COMMITTED_EVENT, ChangeLogPosition};
use reqwest::{StatusCode, header::ACCEPT};
use url::Url;
use uuid::Uuid;

use crate::{
    client::{ApiClient, ensure_success},
    commands::get::{append_string, append_uuid},
    error::CliError,
    sse,
};

/// Longest silence before the connection counts as dead. The API sends a
/// keep-alive comment every 15 seconds.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// First pause before reconnecting; it doubles after each failed attempt.
const MIN_RECONNECT_PAUSE: Duration = Duration::from_secs(1);
const MAX_RECONNECT_PAUSE: Duration = Duration::from_secs(30);

/// What to follow, and from where.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Restrict to changes of one table, such as `tasks`.
    #[arg(long)]
    table: Option<String>,
    /// Restrict to changes filed under one resource ID.
    #[arg(long)]
    resource: Option<Uuid>,
    /// Start after this commit position instead of with the next commit;
    /// 0 replays the whole log.
    #[arg(long)]
    after: Option<ChangeLogPosition>,
    /// Stop after printing this many commits.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    limit: Option<u64>,
}

/// How far a watch got, across reconnections.
#[derive(Default)]
struct Progress {
    /// Last event ID received, sent back as `Last-Event-ID` to resume.
    last_id: Option<String>,
    /// Commits printed so far.
    printed: u64,
    /// Whether any connection was accepted.
    opened: bool,
}

/// Why an open connection stopped.
enum Stop {
    /// As many commits as asked for were printed, or the reader went away.
    Done,
    /// The stream ended or broke; resume on a new connection.
    Lost(String),
}

/// Prints each commit as one JSON line until interrupted, reconnecting after
/// a dropped connection without missing or repeating a commit.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    watch(client, args, &mut io::stdout()).await
}

async fn watch(client: &ApiClient, args: Args, out: &mut impl Write) -> Result<(), CliError> {
    let url = stream_url(client, &args)?;
    let mut progress = Progress::default();
    let mut pause = MIN_RECONNECT_PAUSE;
    loop {
        match follow(client, &url, args.limit, &mut progress, out).await {
            Ok(Stop::Done) => return Ok(()),
            Ok(Stop::Lost(reason)) => {
                // The connection worked, so back off afresh.
                pause = MIN_RECONNECT_PAUSE;
                eprintln!(
                    "magentos: the change log stream {reason}; reconnecting in {}s",
                    pause.as_secs()
                );
                tokio::time::sleep(pause).await;
            }
            // A first connection that fails is a mistake to report, such as a
            // wrong URL or token, not an outage to wait out.
            Err(error) if !progress.opened || !retryable(&error) => return Err(error),
            Err(error) => {
                eprintln!("magentos: {error}; retrying in {}s", pause.as_secs());
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(MAX_RECONNECT_PAUSE);
            }
        }
    }
}

fn stream_url(client: &ApiClient, args: &Args) -> Result<Url, CliError> {
    let mut url = client.versioned_endpoint("logs/stream")?;
    append_string(&mut url, "table", args.table.as_deref());
    append_uuid(&mut url, "resource", args.resource);
    append_string(
        &mut url,
        "after",
        args.after.map(|position| position.to_string()).as_deref(),
    );
    Ok(url)
}

/// Whether a failed connection attempt may succeed later.
fn retryable(error: &CliError) -> bool {
    match error {
        CliError::Http(_) => true,
        CliError::Api { status, .. } => {
            status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS
        }
        _ => false,
    }
}

/// Opens one connection, resuming after the last event received, and prints
/// its commits until it stops. Fails only when the connection is refused.
async fn follow(
    client: &ApiClient,
    url: &Url,
    limit: Option<u64>,
    progress: &mut Progress,
    out: &mut impl Write,
) -> Result<Stop, CliError> {
    let mut request = client
        .http()
        .get(url.clone())
        .header(ACCEPT, "text/event-stream");
    if let Some(id) = &progress.last_id {
        request = request.header("last-event-id", id);
    }
    let mut response = ensure_success(request.send().await?).await?;
    progress.opened = true;

    let mut parser = sse::Parser::default();
    loop {
        let chunk = match tokio::time::timeout(IDLE_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => return Ok(Stop::Lost("ended".to_owned())),
            Ok(Err(error)) => return Ok(Stop::Lost(format!("broke: {error}"))),
            Err(_) => return Ok(Stop::Lost("went silent".to_owned())),
        };
        for event in parser.push(&chunk) {
            if let Some(id) = event.id {
                progress.last_id = Some(id);
            }
            if event.event.as_deref() != Some(CHANGE_LOG_COMMITTED_EVENT) {
                continue;
            }
            match writeln!(out, "{}", event.data).and_then(|()| out.flush()) {
                Ok(()) => {}
                // The reader, such as `head`, has what it wanted.
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(Stop::Done),
                Err(error) => return Err(error.into()),
            }
            progress.printed += 1;
            if limit == Some(progress.printed) {
                return Ok(Stop::Done);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    use axum::{
        Router,
        extract::{RawQuery, State},
        http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
        routing::get,
    };
    use url::Url;

    use super::{Args, watch};
    use crate::{ApiVersion, client::ApiClient, error::CliError};

    /// A request the fake API received: its query and `Last-Event-ID`.
    type Seen = (Option<String>, Option<String>);

    #[derive(Clone, Default)]
    struct FakeApi {
        answers: Arc<Mutex<VecDeque<(StatusCode, &'static str)>>>,
        seen: Arc<Mutex<Vec<Seen>>>,
    }

    /// Serves `answers` in turn on `/v1/logs/stream`, each as a whole body
    /// after which the connection ends.
    async fn fake_api(answers: Vec<(StatusCode, &'static str)>) -> (ApiClient, FakeApi) {
        let fake = FakeApi {
            answers: Arc::new(Mutex::new(answers.into())),
            ..FakeApi::default()
        };
        let app = Router::new()
            .route("/v1/logs/stream", get(answer))
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (client(url), fake)
    }

    async fn answer(
        State(fake): State<FakeApi>,
        RawQuery(query): RawQuery,
        headers: HeaderMap,
    ) -> (StatusCode, [(&'static str, &'static str); 1], &'static str) {
        let last_event_id = headers
            .get("last-event-id")
            .map(|value| value.to_str().unwrap().to_owned());
        fake.seen.lock().unwrap().push((query, last_event_id));
        let (status, body) = fake
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or((StatusCode::SERVICE_UNAVAILABLE, "{}"));
        (status, [(CONTENT_TYPE.as_str(), "text/event-stream")], body)
    }

    fn client(url: Url) -> ApiClient {
        ApiClient::new(url, ApiVersion::V1, None, Some("token".to_owned())).unwrap()
    }

    fn args(limit: u64) -> Args {
        Args {
            table: Some("tasks".to_owned()),
            resource: None,
            after: Some(magentos_contracts::ChangeLogPosition(5)),
            limit: Some(limit),
        }
    }

    #[tokio::test]
    async fn a_watch_resumes_where_it_stopped_through_an_outage() {
        let (client, fake) = fake_api(vec![
            // Opens at position 7, then ends before any commit.
            (StatusCode::OK, "id: 7\n\n"),
            (StatusCode::SERVICE_UNAVAILABLE, "{}"),
            (
                StatusCode::OK,
                ": keep-alive\n\n\
                 id: 8\nevent: io.magentos.change_log.committed.v1\ndata: {\"position\":8}\n\n\
                 event: something.else\ndata: ignored\n\n\
                 id: 9\nevent: io.magentos.change_log.committed.v1\ndata: {\"position\":9}\n\n",
            ),
        ])
        .await;
        let mut out = Vec::new();

        watch(&client, args(2), &mut out).await.unwrap();

        assert_eq!(
            String::from_utf8(out).unwrap(),
            "{\"position\":8}\n{\"position\":9}\n"
        );
        let query = Some("table=tasks&after=5".to_owned());
        assert_eq!(
            *fake.seen.lock().unwrap(),
            [
                (query.clone(), None),
                (query.clone(), Some("7".to_owned())),
                (query, Some("7".to_owned())),
            ]
        );
    }

    #[tokio::test]
    async fn a_refused_first_connection_is_reported_at_once() {
        let (client, fake) = fake_api(vec![(
            StatusCode::UNAUTHORIZED,
            r#"{"code":"UNAUTHENTICATED"}"#,
        )])
        .await;

        let error = watch(&client, args(1), &mut Vec::new()).await.unwrap_err();

        assert!(
            matches!(error, CliError::Api { status, .. } if status == StatusCode::UNAUTHORIZED),
            "{error:?}"
        );
        assert_eq!(fake.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_unreachable_api_is_reported_at_once() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        drop(listener);

        let error = watch(&client(url), args(1), &mut Vec::new())
            .await
            .unwrap_err();

        assert!(matches!(error, CliError::Http(_)), "{error:?}");
    }
}
