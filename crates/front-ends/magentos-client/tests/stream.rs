//! The change log stream against a fake API that drops connections.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    extract::{RawQuery, State},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    routing::get,
};
use magentos_client::{API_UNREACHABLE, ApiClient, ChangeLogStream, StreamItem};
use magentos_contracts::{ChangeLogPosition, ChangeLogStreamQuery};
use url::Url;

/// A request the fake API received: its query and `Last-Event-ID`.
type Seen = (Option<String>, Option<String>);

#[derive(Clone, Default)]
struct FakeApi {
    answers: Arc<Mutex<VecDeque<(StatusCode, String)>>>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

const COMMIT_8: &str =
    r#"{"position":8,"transaction_id":80,"committed_at":"2026-11-10T10:15:00Z","entries":[]}"#;

/// Serves `answers` in turn on `/v1/logs/stream`, each as a whole body after
/// which the connection ends.
async fn fake_api(answers: Vec<(StatusCode, &str)>) -> (Url, FakeApi) {
    let answers = answers
        .into_iter()
        .map(|(status, body)| (status, body.to_owned()));
    let fake = FakeApi {
        answers: Arc::new(Mutex::new(answers.collect())),
        ..FakeApi::default()
    };
    let app = Router::new()
        .route("/v1/logs/stream", get(answer))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, fake)
}

async fn answer(
    State(fake): State<FakeApi>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> (StatusCode, [(&'static str, &'static str); 1], String) {
    let last_event_id = headers
        .get("last-event-id")
        .map(|value| value.to_str().unwrap().to_owned());
    fake.seen.lock().unwrap().push((query, last_event_id));
    let (status, body) = fake
        .answers
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or((StatusCode::SERVICE_UNAVAILABLE, "{}".to_owned()));
    (status, [(CONTENT_TYPE.as_str(), "text/event-stream")], body)
}

fn stream(url: Url) -> ChangeLogStream {
    ApiClient::builder(url)
        .token("operator-token")
        .build()
        .unwrap()
        .change_log_stream(ChangeLogStreamQuery {
            after: Some(ChangeLogPosition(5)),
            resource: None,
            table: Some("tasks".to_owned()),
        })
}

/// What an item says, without its error details.
fn describe(item: &StreamItem) -> String {
    match item {
        StreamItem::Connected => "connected".to_owned(),
        StreamItem::Commit(commit) => commit.data.clone(),
        StreamItem::Lost { reason, retry_in } => format!("lost: {reason}, {retry_in:?}"),
        StreamItem::Retrying { error, retry_in } => {
            format!("retrying: {:?}, {retry_in:?}", error.http_status)
        }
    }
}

#[tokio::test]
async fn a_stream_resumes_where_it_stopped_through_an_outage() {
    let (url, fake) = fake_api(vec![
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
    let mut stream = stream(url);
    let mut items = Vec::new();
    for _ in 0..6 {
        items.push(describe(&stream.next().await.unwrap()));
    }

    assert_eq!(
        items,
        [
            "connected",
            "lost: ended, 1s",
            "retrying: Some(503), 1s",
            "connected",
            "{\"position\":8}",
            "{\"position\":9}",
        ]
    );
    assert_eq!(stream.last_event_id(), Some("9"));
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
    let (url, fake) = fake_api(vec![(
        StatusCode::UNAUTHORIZED,
        r#"{"code":"UNAUTHENTICATED","message":"no valid token","retryable":false}"#,
    )])
    .await;

    let error = stream(url).next().await.unwrap_err();

    assert_eq!(error.code, "UNAUTHENTICATED");
    assert_eq!(error.http_status, Some(401));
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_unreachable_api_is_reported_at_once() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    drop(listener);

    let error = stream(url).next().await.unwrap_err();

    assert_eq!(error.code, API_UNREACHABLE);
    assert!(error.retryable);
}

#[tokio::test]
async fn a_reconnection_refused_for_good_ends_the_stream() {
    let (url, _fake) = fake_api(vec![
        (StatusCode::OK, "id: 7\n\n"),
        (
            StatusCode::UNAUTHORIZED,
            r#"{"code":"UNAUTHENTICATED","message":"token revoked","retryable":false}"#,
        ),
    ])
    .await;
    let mut stream = stream(url);

    assert!(matches!(stream.next().await, Ok(StreamItem::Connected)));
    assert!(matches!(stream.next().await, Ok(StreamItem::Lost { .. })));
    let error = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap_err();

    assert_eq!(error.code, "UNAUTHENTICATED");
}

#[tokio::test]
async fn a_commit_decodes_into_the_contract_type() {
    let body = format!("id: 8\nevent: io.magentos.change_log.committed.v1\ndata: {COMMIT_8}\n\n");
    let (url, _fake) = fake_api(vec![(StatusCode::OK, &body)]).await;
    let mut stream = stream(url);
    stream.next().await.unwrap();

    let Ok(StreamItem::Commit(commit)) = stream.next().await else {
        panic!("expected a commit");
    };
    let commit = commit.decode().unwrap();

    assert_eq!(commit.position, ChangeLogPosition(8));
    assert_eq!(commit.transaction_id, 80);
    assert!(commit.entries.is_empty());
}

#[tokio::test]
async fn the_live_analytics_stream_reconnects_and_keeps_the_snapshots() {
    let snapshot = r#"{"at":"2026-12-10T10:00:00Z","running":[],"running_total":2,"queues":[],"waiting_total":0,"slots":{"hosts":0,"busy":0,"idle":0,"stale":0},"recent":[],"alerts":[],"freshness":{"as_of":null,"lag_seconds":null}}"#;
    let body = format!("event: io.magentos.analytics.live.v1\ndata: {snapshot}\n\n");
    let served = Arc::new(Mutex::new(0_u32));
    let count = served.clone();
    let app = Router::new().route(
        "/analytics/v1/live",
        get(move || {
            let body = body.clone();
            let count = count.clone();
            async move {
                *count.lock().unwrap() += 1;
                ([(CONTENT_TYPE.as_str(), "text/event-stream")], body)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = ApiClient::builder(url)
        .token("admin-token")
        .build()
        .unwrap();
    let mut stream = client.analytics_live_stream();

    let mut snapshots = 0;
    while snapshots < 2 {
        match stream.next().await.unwrap() {
            StreamItem::Commit(commit) => {
                let live: magentos_contracts::LiveSnapshot =
                    serde_json::from_str(&commit.data).unwrap();
                assert_eq!(live.running_total, 2);
                snapshots += 1;
            }
            StreamItem::Connected | StreamItem::Lost { .. } => {}
            item @ StreamItem::Retrying { .. } => panic!("{}", describe(&item)),
        }
    }
    assert_eq!(
        *served.lock().unwrap(),
        2,
        "a snapshot again on reconnecting"
    );
}
