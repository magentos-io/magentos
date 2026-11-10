//! Cross-origin access for browser clients, such as a web console served from
//! another origin.

use std::time::Duration;

use axum::http::{HeaderName, HeaderValue, Method, header};
use magentos_contracts::ACTOR_HEADER;
use thiserror::Error;
use tower_http::cors::{AllowOrigin, CorsLayer};
use url::Url;

/// How long a browser may cache a preflight answer.
const PREFLIGHT_MAX_AGE: Duration = Duration::from_secs(600);

/// A configured CORS origin that is not exactly `scheme://host[:port]`.
#[derive(Debug, Eq, Error, PartialEq)]
#[error(
    "{origin:?} is not an origin; write it as scheme://host[:port], \
     such as http://localhost:5173{}",
    suggestion.as_ref().map(|origin| format!(" (did you mean {origin}?)")).unwrap_or_default()
)]
pub struct InvalidOrigin {
    origin: String,
    suggestion: Option<String>,
}

/// Parses a comma-separated list of origins allowed to call the API from a
/// browser. Blank entries are ignored, so an empty list allows none.
///
/// Each origin must be written as browsers send it, such as
/// `https://console.example.com`: no path, wildcard, or default port.
pub fn parse_allowed_origins(value: &str) -> Result<Vec<HeaderValue>, InvalidOrigin> {
    value
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(parse_origin)
        .collect()
}

fn parse_origin(origin: &str) -> Result<HeaderValue, InvalidOrigin> {
    let invalid = |suggestion| InvalidOrigin {
        origin: origin.to_owned(),
        suggestion,
    };
    let url = Url::parse(origin).map_err(|_| invalid(None))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid(None));
    }
    let serialized = url.origin().ascii_serialization();
    if origin.strip_suffix('/').unwrap_or(origin) != serialized {
        return Err(invalid(Some(serialized)));
    }
    HeaderValue::from_str(&serialized).map_err(|_| invalid(None))
}

/// Lets browsers on `origins` call the API with a bearer token, and read the
/// change log stream. Returns `None` when no origin is allowed.
pub(crate) fn cors_layer(origins: Vec<HeaderValue>) -> Option<CorsLayer> {
    if origins.is_empty() {
        return None;
    }
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
            .allow_headers([
                header::AUTHORIZATION,
                header::CONTENT_TYPE,
                HeaderName::from_static("idempotency-key"),
                HeaderName::from_static(ACTOR_HEADER),
                HeaderName::from_static("last-event-id"),
            ])
            .expose_headers([HeaderName::from_static("x-request-id"), header::RETRY_AFTER])
            .max_age(PREFLIGHT_MAX_AGE),
    )
}

#[cfg(test)]
mod tests {
    use super::{InvalidOrigin, parse_allowed_origins};

    #[test]
    fn origins_are_listed_with_commas() {
        let origins =
            parse_allowed_origins(" http://localhost:5173, https://console.example.com/ ,")
                .unwrap();

        assert_eq!(
            origins,
            ["http://localhost:5173", "https://console.example.com"]
        );
        assert!(parse_allowed_origins("").unwrap().is_empty());
    }

    #[test]
    fn anything_but_an_exact_origin_is_refused() {
        for value in [
            "*",
            "localhost:5173",
            "null",
            "file:///tmp/console",
            "ftp://example.com",
            "https://console.example.com/app",
            "https://console.example.com?mode=dark",
            "https://user@console.example.com",
        ] {
            assert!(parse_allowed_origins(value).is_err(), "{value}");
        }
    }

    #[test]
    fn a_non_canonical_origin_suggests_its_canonical_form() {
        assert_eq!(
            parse_allowed_origins("https://Console.Example.com:443"),
            Err(InvalidOrigin {
                origin: "https://Console.Example.com:443".to_owned(),
                suggestion: Some("https://console.example.com".to_owned()),
            })
        );
    }
}
