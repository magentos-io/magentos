//! `/identity/*` and `/analytics/*`, forwarded unchanged to the identity and
//! analytics services, so clients, the browser console included, reach them
//! through the API's origin without knowing where they run. The API adds
//! nothing and checks nothing here: each service authenticates its own
//! routes.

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
    let (parts, body) = request.into_parts();
    let mut url = base.clone();
    url.set_path(parts.uri.path());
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
    let body = response.bytes().await.ok()?;
    let mut answer = Response::new(Body::from(body));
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
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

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
