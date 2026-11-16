//! The localhost listener of the browser OAuth flow, driven like a browser
//! following the provider's redirect.
#![cfg(feature = "loopback")]

use std::time::Duration;

use magentos_client::oauth::{Callback, Loopback, LoopbackError};

async fn redirect(port: u16, query: &str) -> String {
    reqwest::get(format!("http://127.0.0.1:{port}/callback?{query}"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

#[tokio::test]
async fn the_code_and_state_of_the_redirect_come_back() {
    let loopback = Loopback::bind(0).await.unwrap();
    let port = loopback.port();
    let waiting = tokio::spawn(loopback.wait(Duration::from_secs(5)));

    let page = redirect(port, "code=abc&state=xyz").await;

    assert!(page.contains("You can close this window"), "{page}");
    assert_eq!(
        waiting.await.unwrap().unwrap(),
        Callback {
            code: "abc".to_owned(),
            state: "xyz".to_owned(),
        }
    );
}

#[tokio::test]
async fn a_refusal_is_reported_with_the_provider_description() {
    let loopback = Loopback::bind(0).await.unwrap();
    let port = loopback.port();
    let waiting = tokio::spawn(loopback.wait(Duration::from_secs(5)));

    redirect(
        port,
        "error=access_denied&error_description=The+user+denied+access",
    )
    .await;

    let error = waiting.await.unwrap().unwrap_err();
    assert!(matches!(error, LoopbackError::Refused(_)), "{error:?}");
    assert_eq!(error.to_string(), "The user denied access");
}

#[tokio::test]
async fn a_redirect_without_state_is_refused() {
    let loopback = Loopback::bind(0).await.unwrap();
    let port = loopback.port();
    let waiting = tokio::spawn(loopback.wait(Duration::from_secs(5)));

    redirect(port, "code=abc").await;

    assert!(matches!(
        waiting.await.unwrap(),
        Err(LoopbackError::Incomplete)
    ));
}

#[tokio::test]
async fn waiting_gives_up_and_dropping_frees_the_port() {
    let loopback = Loopback::bind(0).await.unwrap();
    let port = loopback.port();

    assert!(matches!(
        loopback.wait(Duration::from_millis(50)).await,
        Err(LoopbackError::TimedOut)
    ));
    let again = Loopback::bind(port).await.unwrap();
    drop(again);
    // The aborted server lets go of the socket on its next turn.
    for _ in 0..50 {
        if Loopback::bind(port).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("port {port} stayed taken after the listener was dropped");
}
