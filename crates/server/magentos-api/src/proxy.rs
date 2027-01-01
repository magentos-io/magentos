//! `/identity/*` and `/analytics/*`, forwarded unchanged to the identity and
//! analytics services, so clients, the browser console included, reach them
//! through the API's origin without knowing where they run. The API adds
//! nothing and checks nothing here: each service authenticates its own
//! routes.
//!
//! Answers are relayed as they arrive, never buffered, so a stream of
//! server-sent events such as `/analytics/v1/live` passes event by event.
//! The forwarding client sets no overall timeout, which would cut streams.

use axum::{
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
};

use url::Url;

use crate::{error::ApiError, state::AppState};

/// Largest request body forwarded: both services take forms and small JSON
/// documents.
const MAX_BODY_BYTES: usize = 64 * 1024;

/// Headers that describe one hop, not the message, and are never forwarded.
const HOP_BY_HOP: [HeaderName; 4] = [
    header::CONNECTION,
    header::HOST,
    header::TRANSFER_ENCODING,
    header::CONTENT_LENGTH,
];

/// Forwards a request under `/identity` to the identity service.
pub(crate) async fn identity(State(state): State<AppState>, request: Request) -> Response {
    let Some(base) = state.identity_url.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    forward(&state.identity_http, base, request)
        .await
        .unwrap_or_else(|| StatusCode::BAD_GATEWAY.into_response())
}

/// Forwards `/.well-known/oauth-authorization-server/identity` (and its
/// OpenID Connect name) to the identity service's own metadata document.
/// OAuth clients look for an issuer with a path, such as `<host>/identity`,
/// at the well-known path with the issuer's path appended (RFC 8414).
pub(crate) async fn identity_discovery(
    State(state): State<AppState>,
    request: Request,
) -> Response {
    let Some(base) = state.identity_url.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let document = request
        .uri()
        .path()
        .trim_start_matches("/.well-known/")
        .trim_end_matches("/identity")
        .to_owned();
    forward_as(
        &state.identity_http,
        base,
        request,
        Some(&format!("/identity/.well-known/{document}")),
    )
    .await
    .unwrap_or_else(|| StatusCode::BAD_GATEWAY.into_response())
}

/// Forwards a request under `/analytics` to the analytics service. Without
/// one, or while it is away, the answer says so: the rest of the API works
/// without it.
pub(crate) async fn analytics(State(state): State<AppState>, request: Request) -> Response {
    let Some(base) = state.analytics_url.as_ref() else {
        return ApiError::AnalyticsDisabled.into_response();
    };
    forward(&state.http, base, request)
        .await
        .unwrap_or_else(|| ApiError::AnalyticsUnavailable.into_response())
}

/// Forwards one request, path and query unchanged, or `None` when the
/// service cannot be reached.
async fn forward(http: &reqwest::Client, base: &Url, request: Request) -> Option<Response> {
    forward_as(http, base, request, None).await
}

/// [`forward`], under `path` instead of the request's own when it is given.
async fn forward_as(
    http: &reqwest::Client,
    base: &Url,
    request: Request,
    path: Option<&str>,
) -> Option<Response> {
    let (parts, body) = request.into_parts();
    let mut url = base.clone();
    url.set_path(path.unwrap_or(parts.uri.path()));
    url.set_query(parts.uri.query());
    let Ok(body) = to_bytes(body, MAX_BODY_BYTES).await else {
        return Some(StatusCode::PAYLOAD_TOO_LARGE.into_response());
    };

    let response = http
        .request(parts.method, url)
        .headers(forwarded(&parts.headers))
        .body(body)
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(%error, service = %base, "a service behind the API is unreachable");
            return None;
        }
    };
    let status = response.status();
    let headers = forwarded(response.headers());
    let mut answer = Response::new(Body::from_stream(response.bytes_stream()));
    *answer.status_mut() = status;
    *answer.headers_mut() = headers;
    Some(answer)
}

/// The client of forwarded requests. It follows no redirect, so the
/// browser gets the identity service's own, such as to a provider's sign-in.
pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("a client without custom TLS always builds")
}

fn forwarded(headers: &HeaderMap) -> HeaderMap {
    let mut kept = headers.clone();
    for name in &HOP_BY_HOP {
        kept.remove(name);
    }
    kept
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::{body::Body, http::Request, response::sse::Event, routing::get};
    use futures_util::StreamExt;
    use url::Url;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    #[tokio::test]
    async fn a_stream_passes_event_by_event() {
        // A service that sends one event, then holds the stream open.
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let released = std::sync::Arc::new(std::sync::Mutex::new(Some(released)));
        let service = axum::Router::new().route(
            "/analytics/v1/live",
            get(move || {
                let released = released.lock().unwrap().take().unwrap();
                async move {
                    let first = futures_util::stream::once(async {
                        Ok::<_, std::convert::Infallible>(Event::default().event("e").data("1"))
                    });
                    let second = futures_util::stream::once(async move {
                        let _ = released.await;
                        Ok(Event::default().event("e").data("2"))
                    });
                    axum::response::sse::Sse::new(first.chain(second))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });

        let request = Request::get("/analytics/v1/live")
            .body(Body::empty())
            .unwrap();
        let response = super::forward(&super::client(), &base, request)
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let mut body = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(5), body.next())
            .await
            .expect("the first event before the stream ends")
            .unwrap()
            .unwrap();
        assert_eq!(&first[..], b"event: e\ndata: 1\n\n");
        release.send(()).unwrap();
        let second = body.next().await.unwrap().unwrap();
        assert_eq!(&second[..], b"event: e\ndata: 2\n\n");
    }

    #[tokio::test]
    async fn a_redirect_is_handed_back_not_followed() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/identity/v1/login/dex"))
            .respond_with(
                ResponseTemplate::new(303)
                    .insert_header("location", "https://idp.example.com/authorize"),
            )
            .mount(&server)
            .await;

        let response = super::client()
            .get(format!("{}/identity/v1/login/dex", server.uri()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 303);
        assert_eq!(
            response.headers()["location"],
            "https://idp.example.com/authorize"
        );
    }
}
