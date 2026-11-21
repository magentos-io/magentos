//! The web console, served from the API's own origin.
//!
//! Built with the `console` feature, the API embeds `web/dist` (the output of
//! `npm run build` in `web/`) in release builds and reads it from disk in
//! debug builds. Every path that no route matches is answered from it: a file
//! if one exists, otherwise `index.html`, so the console's own routes such as
//! `/tasks/<id>` survive a reload. `/v1` paths are never the console's.

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../../web/dist"]
#[allow_missing = true]
struct Assets;

/// The console loads nothing from elsewhere: its scripts, styles, and fonts
/// are its own files, and it talks only to this origin.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; \
     style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; \
     connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// Vite names the files under `assets/` after their content, so they never
/// change; everything else, `index.html` first, must be checked every time.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const REVALIDATE: &str = "no-cache";

/// Answers a request no route matched.
pub(crate) async fn serve(method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path();
    if path == "/v1" || path.starts_with("/v1/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if method != Method::GET && method != Method::HEAD {
        return StatusCode::NOT_FOUND.into_response();
    }

    let file = path.trim_start_matches('/');
    if !file.is_empty()
        && let Some(asset) = Assets::get(file)
    {
        let cache = if file.starts_with("assets/") {
            IMMUTABLE
        } else {
            REVALIDATE
        };
        return respond(file, asset, cache, &headers);
    }
    // A missing file is not a console route: answer 404 rather than a page
    // the browser would try to run as a script.
    if file
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    match Assets::get("index.html") {
        Some(index) => respond("index.html", index, REVALIDATE, &headers),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "The web console is not built. Run `npm ci && npm run build` in web/, \
             then rebuild the API with `--features console`.\n",
        )
            .into_response(),
    }
}

fn respond(
    name: &str,
    asset: rust_embed::EmbeddedFile,
    cache: &'static str,
    request: &HeaderMap,
) -> Response {
    let etag = format!("\"{}\"", hex(&asset.metadata.sha256_hash()));
    let mut response = if request
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|tag| tag.trim() == etag))
    {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        Response::new(Body::from(asset.data.into_owned()))
    };

    let headers = response.headers_mut();
    if let Ok(mime) = HeaderValue::from_str(asset.metadata.mimetype()) {
        headers.insert(header::CONTENT_TYPE, mime);
    }
    if let Ok(etag) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, etag);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if name.ends_with(".html") {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CONTENT_SECURITY_POLICY),
        );
        headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    response
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, Method, StatusCode, Uri, header};

    use super::{Assets, serve};

    async fn get(path: &str) -> axum::response::Response {
        serve(Method::GET, path.parse::<Uri>().unwrap(), HeaderMap::new()).await
    }

    #[tokio::test]
    async fn api_paths_are_never_the_console() {
        assert_eq!(get("/v1/unknown").await.status(), StatusCode::NOT_FOUND);
        assert_eq!(get("/v1").await.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_missing_file_is_not_found_rather_than_the_page() {
        assert_eq!(
            get("/assets/missing-0000.js").await.status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn mutations_are_not_answered_with_the_page() {
        let response = serve(Method::POST, "/tasks".parse().unwrap(), HeaderMap::new()).await;

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn console_routes_get_the_page_or_say_it_is_not_built() {
        let response = get("/tasks/0f3c").await;

        if Assets::get("index.html").is_some() {
            assert_eq!(response.status(), StatusCode::OK);
            let headers = response.headers();
            assert!(
                headers[header::CONTENT_TYPE]
                    .to_str()
                    .unwrap()
                    .starts_with("text/html")
            );
            assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
            assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
        } else {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
    }

    /// `folder` must resolve to `web/dist`: a path that points nowhere embeds
    /// nothing, and the console answers 503 even though it is built.
    #[test]
    fn a_built_console_is_found() {
        let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../web/dist/index.html")
            .exists();

        assert_eq!(Assets::get("index.html").is_some(), built);
    }

    #[tokio::test]
    async fn an_unchanged_page_is_not_sent_again() {
        let first = get("/").await;
        let Some(etag) = first.headers().get(header::ETAG).cloned() else {
            return; // Not built: nothing to revalidate.
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, etag);

        let second = serve(Method::GET, "/".parse().unwrap(), headers).await;

        assert_eq!(second.status(), StatusCode::NOT_MODIFIED);
    }
}
