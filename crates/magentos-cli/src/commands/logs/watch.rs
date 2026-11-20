//! `magentos logs watch`: follows the change log stream as commits happen.

use std::io::{self, Write};

use clap::Args as ClapArgs;
use magentos_client::StreamItem;
use magentos_contracts::{ChangeLogPosition, ChangeLogStreamQuery};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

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

/// Prints each commit as one JSON line until interrupted, reconnecting after
/// a dropped connection without missing or repeating a commit.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    watch(client, args, &mut io::stdout()).await
}

async fn watch(client: &ApiClient, args: Args, out: &mut impl Write) -> Result<(), CliError> {
    let mut stream = client.api().change_log_stream(ChangeLogStreamQuery {
        after: args.after,
        resource: args.resource,
        table: args.table,
    });
    let mut printed = 0;
    loop {
        match stream.next().await? {
            StreamItem::Connected => {}
            StreamItem::Commit(commit) => {
                match writeln!(out, "{}", commit.data).and_then(|()| out.flush()) {
                    Ok(()) => {}
                    // The reader, such as `head`, has what it wanted.
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
                    Err(error) => return Err(error.into()),
                }
                printed += 1;
                if args.limit == Some(printed) {
                    return Ok(());
                }
            }
            StreamItem::Lost { reason, retry_in } => eprintln!(
                "magentos: the change log stream {reason}; reconnecting in {}s",
                retry_in.as_secs()
            ),
            StreamItem::Retrying { error, retry_in } => {
                eprintln!("magentos: {error}; retrying in {}s", retry_in.as_secs());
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
        ApiClient::new(url, ApiVersion::V1, Some("token".to_owned()), None).unwrap()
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
        let query = Some("after=5&table=tasks".to_owned());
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
            r#"{"code":"UNAUTHENTICATED","message":"no valid token","retryable":false}"#,
        )])
        .await;

        let error = watch(&client, args(1), &mut Vec::new()).await.unwrap_err();

        assert!(
            matches!(&error, CliError::Client(error) if error.code == "UNAUTHENTICATED" && error.http_status == Some(401)),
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

        assert!(
            matches!(&error, CliError::Client(error) if error.code == magentos_client::API_UNREACHABLE),
            "{error:?}"
        );
    }
}
