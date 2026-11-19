//! A browser's session end to end: a real WebSocket, a real terminal, and an
//! API that answers `GET /v1/me`.

use std::{path::PathBuf, time::Duration};

use futures_util::{SinkExt, StreamExt};
use magentos_contracts::{
    SHELL_PROTOCOL, ShellClientMessage, ShellErrorCode, ShellServerMessage, capability,
};
use magentos_shell::{SHELL_PATH, ShellConfig, router};
use serde_json::json;
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

const TOKEN: &str = "operator-token-0123456789abcdef";

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// An API that grants `capabilities` to every token.
async fn api(capabilities: &[&str]) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "principal": {"kind": "operator", "label": null},
            "server_version": "1.18.0",
            "capabilities": capabilities,
        })))
        .mount(&server)
        .await;
    server
}

/// Starts a shell that runs `/bin/sh` against `api`, and returns its address.
async fn shell(api: &MockServer, max_sessions: usize) -> String {
    let config = ShellConfig::from_values(
        Some(&api.uri()),
        "127.0.0.1:0",
        max_sessions,
        Duration::from_secs(60),
        [],
        PathBuf::from("/bin/sh"),
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(config)).await });
    format!("ws://{address}{SHELL_PATH}")
}

async fn connect(url: &str) -> Socket {
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert(
        "sec-websocket-protocol",
        HeaderValue::from_static(SHELL_PROTOCOL),
    );
    connect_async(request).await.unwrap().0
}

async fn start(socket: &mut Socket) {
    let start = ShellClientMessage::Start {
        token: TOKEN.to_owned(),
        user: None,
        cols: 80,
        rows: 24,
    };
    socket
        .send(Message::text(serde_json::to_string(&start).unwrap()))
        .await
        .unwrap();
}

/// The next control message, collecting terminal output on the way.
async fn next_control(socket: &mut Socket, output: &mut Vec<u8>) -> ShellServerMessage {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), socket.next())
            .await
            .expect("the shell answers in time")
            .expect("the socket stays open")
            .unwrap();
        match message {
            Message::Text(text) => return serde_json::from_str(text.as_str()).unwrap(),
            Message::Binary(bytes) => output.extend_from_slice(&bytes),
            _ => {}
        }
    }
}

#[tokio::test]
async fn runs_commands_and_reports_the_exit_code() {
    let api = api(&[capability::SHELL_USE]).await;
    let mut socket = connect(&shell(&api, 4).await).await;
    start(&mut socket).await;
    let mut output = Vec::new();
    assert_eq!(
        next_control(&mut socket, &mut output).await,
        ShellServerMessage::Ready
    );

    socket
        .send(Message::binary(
            b"echo \"token=${MAGENTOS_TOKEN:+set} sum=$((40 + 2))\"; exit 3\n".to_vec(),
        ))
        .await
        .unwrap();

    assert_eq!(
        next_control(&mut socket, &mut output).await,
        ShellServerMessage::Exit { code: Some(3) }
    );
    let output = String::from_utf8_lossy(&output);
    assert!(output.contains("token=set sum=42"), "{output}");
    assert!(
        !output.contains(TOKEN),
        "the token is never echoed: {output}"
    );
}

#[tokio::test]
async fn refuses_a_token_without_the_shell_capability() {
    let api = api(&[capability::TASK_READ]).await;
    let mut socket = connect(&shell(&api, 4).await).await;
    start(&mut socket).await;

    match next_control(&mut socket, &mut Vec::new()).await {
        ShellServerMessage::Error { code, .. } => assert_eq!(code, ShellErrorCode::Forbidden),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn refuses_a_session_past_the_limit() {
    let api = api(&[capability::SHELL_USE]).await;
    let url = shell(&api, 1).await;
    let mut first = connect(&url).await;
    start(&mut first).await;
    assert_eq!(
        next_control(&mut first, &mut Vec::new()).await,
        ShellServerMessage::Ready
    );

    let mut second = connect(&url).await;
    match next_control(&mut second, &mut Vec::new()).await {
        ShellServerMessage::Error { code, .. } => {
            assert_eq!(code, ShellErrorCode::TooManySessions);
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn refuses_a_first_message_that_does_not_start() {
    let api = api(&[capability::SHELL_USE]).await;
    let mut socket = connect(&shell(&api, 4).await).await;
    socket
        .send(Message::text(r#"{"type":"resize","cols":80,"rows":24}"#))
        .await
        .unwrap();

    match next_control(&mut socket, &mut Vec::new()).await {
        ShellServerMessage::Error { code, .. } => assert_eq!(code, ShellErrorCode::InvalidMessage),
        other => panic!("expected a refusal, got {other:?}"),
    }
}
