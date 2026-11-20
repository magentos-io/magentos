//! HTTP-level tests for browser clients: the change log stream and CORS.

use std::time::Duration;

use axum::{
    Router,
    body::{Body, BodyDataStream, to_bytes},
    http::{HeaderMap, Method, Request, StatusCode, header},
    middleware::map_request,
};
use magentos_contracts::CHANGE_LOG_COMMITTED_EVENT;
use magentos_domain::BaseUrlPolicy;
use magentos_storage::SecretCipher;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::watch;
use tokio_stream::StreamExt;
use tower::ServiceExt;

use super::{
    TEST_OPERATOR_TOKEN, TEST_ROOT_KEY, app, offline_app, operator_by_default, post, project_body,
    put, seed_owner,
};
use crate::{
    auth::OperatorToken,
    compose,
    cors::{cors_layer, parse_allowed_origins},
    routes::router,
    state::AppState,
};

/// How long a test waits for the next event before failing.
const EVENT_TIMEOUT: Duration = Duration::from_secs(10);

/// One server-sent event.
#[derive(Debug)]
struct Event {
    id: String,
    event: String,
    data: Value,
}

/// An open change log stream, read one event at a time.
struct EventStream {
    headers: HeaderMap,
    body: BodyDataStream,
    buffer: String,
}

impl EventStream {
    /// Opens `path`, resuming after `last_event_id` when given.
    async fn open(app: &Router, path: &str, last_event_id: Option<&str>) -> Self {
        let mut request = Request::get(path);
        if let Some(id) = last_event_id {
            request = request.header("last-event-id", id);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        Self {
            headers: response.headers().clone(),
            body: response.into_body().into_data_stream(),
            buffer: String::new(),
        }
    }

    /// Returns the next event, skipping keep-alive comments and frames that
    /// carry only an ID, or `None` once the server ends the stream.
    async fn next(&mut self) -> Option<Event> {
        loop {
            let frame = self.next_frame().await?;
            if let (Some(id), Some(event), Some(data)) = (frame.id, frame.event, frame.data) {
                return Some(Event { id, event, data });
            }
        }
    }

    /// Returns the next frame, or `None` once the server ends the stream.
    async fn next_frame(&mut self) -> Option<Frame> {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let frame: String = self.buffer.drain(..end + 2).collect();
                return Some(parse_frame(&frame));
            }
            let chunk = tokio::time::timeout(EVENT_TIMEOUT, self.body.next())
                .await
                .expect("the stream must send an event in time")?;
            self.buffer
                .push_str(std::str::from_utf8(&chunk.unwrap()).unwrap());
        }
    }
}

/// The fields of one frame; a keep-alive comment has none.
#[derive(Debug, Default)]
struct Frame {
    id: Option<String>,
    event: Option<String>,
    data: Option<Value>,
}

fn parse_frame(frame: &str) -> Frame {
    let mut parsed = Frame::default();
    for line in frame.lines() {
        match line.split_once(':') {
            Some(("id", value)) => parsed.id = Some(value.trim_start().to_owned()),
            Some(("event", value)) => parsed.event = Some(value.trim_start().to_owned()),
            Some(("data", value)) => {
                parsed.data = Some(serde_json::from_str(value.trim_start()).unwrap());
            }
            _ => {}
        }
    }
    parsed
}

async fn create_project(app: &Router, name: &str) -> String {
    let (status, project) = post(app, "/v1/projects", Some(name), project_body(name)).await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    project["id"].as_str().unwrap().to_owned()
}

/// Tables of an event's entries, in order.
fn tables(event: &Event) -> Vec<&str> {
    event.data["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["table"].as_str().unwrap())
        .collect()
}

/// Sends a GET with extra headers and decodes the JSON answer.
async fn get_with(app: &Router, path: &str, headers: &[(&str, &str)]) -> (StatusCode, Value) {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stream_delivers_each_commit_made_after_it_opened(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let mut stream = EventStream::open(&app, "/v1/logs/stream", None).await;
    assert_eq!(stream.headers[header::CONTENT_TYPE], "text/event-stream");
    assert_eq!(stream.headers["x-accel-buffering"], "no");

    let project_id = create_project(&app, "streamed").await;

    let event = stream.next().await.unwrap();
    assert_eq!(event.event, CHANGE_LOG_COMMITTED_EVENT);
    assert_eq!(event.id, event.data["position"].to_string());
    assert_eq!(tables(&event), ["projects"]);
    let entry = &event.data["entries"][0];
    assert_eq!(entry["change"], "insert");
    assert_eq!(entry["record_key"], project_id);
    assert_eq!(entry["operation"], "projects.create");
    assert_eq!(entry["actor_kind"], "operator");
    assert_eq!(entry["transaction_id"], event.data["transaction_id"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stream_opens_with_the_position_it_starts_after(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);

    // The organization above is the only commit so far.
    let mut stream = EventStream::open(&app, "/v1/logs/stream", None).await;
    let opening = stream.next_frame().await.unwrap();
    assert_eq!(opening.id.as_deref(), Some("1"), "{opening:?}");
    assert!(
        opening.event.is_none() && opening.data.is_none(),
        "{opening:?}"
    );

    let mut resumed = EventStream::open(&app, "/v1/logs/stream?after=0", None).await;
    assert_eq!(resumed.next_frame().await.unwrap().id.as_deref(), Some("0"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stream_resumes_after_the_last_event_it_delivered(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let mut stream = EventStream::open(&app, "/v1/logs/stream", None).await;
    let first = create_project(&app, "first").await;
    let second = create_project(&app, "second").await;
    let delivered = stream.next().await.unwrap();
    assert_eq!(delivered.data["entries"][0]["record_key"], first);
    drop(stream);

    // `Last-Event-ID`, which browsers send on reconnect, wins over `after`.
    let mut resumed = EventStream::open(&app, "/v1/logs/stream?after=0", Some(&delivered.id)).await;
    let next = resumed.next().await.unwrap();
    assert_eq!(next.data["entries"][0]["record_key"], second);

    // From the start, the stream replays history before the projects.
    let mut replay = EventStream::open(&app, "/v1/logs/stream?after=0", None).await;
    assert_eq!(tables(&replay.next().await.unwrap()), ["organizations"]);
    assert_eq!(replay.next().await.unwrap().id, delivered.id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_resource_filter_streams_only_the_commits_that_touch_it(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let watched = create_project(&app, "watched").await;
    let mut stream =
        EventStream::open(&app, &format!("/v1/logs/stream?resource={watched}"), None).await;

    create_project(&app, "other").await;
    let (status, tag) = put(
        &app,
        &format!("/v1/tags/project/{watched}/team"),
        Some("tag-watched"),
        json!({"value": "platform"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tag}");

    let event = stream.next().await.unwrap();
    assert_eq!(tables(&event), ["resource_tags"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_table_filter_streams_only_that_table(pool: PgPool) {
    seed_owner(&pool).await;
    let app = app(pool);
    let mut stream = EventStream::open(&app, "/v1/logs/stream?table=users", None).await;

    create_project(&app, "ignored").await;
    let (status, user) = post(&app, "/v1/users", Some("user"), json!({"name": "ada"})).await;
    assert_eq!(status, StatusCode::CREATED, "{user}");

    let event = stream.next().await.unwrap();
    assert_eq!(tables(&event), ["users"]);
    assert_eq!(event.data["entries"][0]["record_key"], user["id"]);
}

#[tokio::test]
async fn stream_positions_must_be_non_negative_integers() {
    let app = offline_app();

    for (path, headers) in [
        ("/v1/logs/stream", vec![("last-event-id", "abc")]),
        ("/v1/logs/stream", vec![("last-event-id", "-3")]),
        ("/v1/logs/stream?after=-1", vec![]),
        ("/v1/logs/stream?after=abc", vec![]),
        ("/v1/logs/stream?resource=not-a-uuid", vec![]),
    ] {
        let (status, error) = get_with(&app, path, &headers).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {headers:?}");
        assert_eq!(error["code"], "VALIDATION_FAILED", "{path} {headers:?}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn shutting_down_ends_open_streams(pool: PgPool) {
    let (shutdown, stop) = watch::channel(false);
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    let state = AppState::with_policy(
        pool,
        cipher,
        BaseUrlPolicy::default(),
        OperatorToken::new(TEST_OPERATOR_TOKEN),
        stop,
    )
    .without_oauth_environment();
    let app = router(state).layer(map_request(operator_by_default));
    let mut stream = EventStream::open(&app, "/v1/logs/stream", None).await;

    shutdown.send(true).unwrap();

    assert!(stream.next().await.is_none());
}

/// The composed application, allowing the given browser origins.
fn cors_app(origins: &str) -> Router {
    let pool = PgPool::connect_lazy("postgres://offline.invalid/magentos").unwrap();
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    compose(
        AppState::new(pool, cipher),
        cors_layer(parse_allowed_origins(origins).unwrap()),
    )
}

async fn preflight(app: &Router, origin: &str) -> (StatusCode, HeaderMap) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/v1/logs/stream")
                .header(header::ORIGIN, origin)
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "authorization,last-event-id",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    (response.status(), response.headers().clone())
}

#[tokio::test]
async fn allowed_origins_pass_preflight_without_a_token() {
    let app = cors_app("http://localhost:5173");

    let (status, headers) = preflight(&app, "http://localhost:5173").await;
    assert!(status.is_success(), "{status}");
    assert_eq!(
        headers[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
    let allowed = headers[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap();
    for name in ["authorization", "last-event-id", "idempotency-key"] {
        assert!(allowed.contains(name), "{allowed}");
    }

    // Answers carry the header too, and expose the request ID.
    let response = app
        .clone()
        .oneshot(
            Request::get("/healthz")
                .header(header::ORIGIN, "http://localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
    assert!(
        response.headers()[header::ACCESS_CONTROL_EXPOSE_HEADERS]
            .to_str()
            .unwrap()
            .contains("x-request-id")
    );
}

#[tokio::test]
async fn other_origins_get_no_cors_grant() {
    for app in [cors_app("http://localhost:5173"), cors_app("")] {
        let (_, headers) = preflight(&app, "https://elsewhere.example").await;
        assert!(
            !headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
            "{headers:?}"
        );
    }
}
