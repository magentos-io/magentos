//! `/identity/*`, forwarded unchanged to the identity service, so clients,
//! the browser console included, reach it through the API's origin without
//! knowing where it runs. The API adds nothing and checks nothing here: the
//! identity service authenticates its own routes.

use axum::{
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
};

use crate::state::AppState;

/// Largest request body forwarded: the identity service's requests are forms
/// and small JSON documents.
const MAX_BODY_BYTES: usize = 64 * 1024;

/// Headers that describe one hop, not the message, and are never forwarded.
const HOP_BY_HOP: [HeaderName; 4] = [
    header::CONNECTION,
    header::HOST,
    header::TRANSFER_ENCODING,
    header::CONTENT_LENGTH,
];

/// Forwards one request, path and query unchanged.
pub(crate) async fn forward(State(state): State<AppState>, request: Request) -> Response {
    let Some(base) = state.identity_url.as_ref() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (parts, body) = request.into_parts();
    let mut url = base.clone();
    url.set_path(parts.uri.path());
    url.set_query(parts.uri.query());
    let Ok(body) = to_bytes(body, MAX_BODY_BYTES).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };

    let response = state
        .http
        .request(parts.method, url)
        .headers(forwarded(&parts.headers))
        .body(body)
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(%error, "the identity service is unreachable");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let status = response.status();
    let headers = forwarded(response.headers());
    let Ok(body) = response.bytes().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let mut answer = Response::new(Body::from(body));
    *answer.status_mut() = status;
    *answer.headers_mut() = headers;
    answer
}

fn forwarded(headers: &HeaderMap) -> HeaderMap {
    let mut kept = headers.clone();
    for name in &HOP_BY_HOP {
        kept.remove(name);
    }
    kept
}
