//! Hardened HTTP transport shared by every tracker adapter.
//!
//! Connection owners choose the host an adapter talks to, so the transport
//! refuses redirects, bounds time and response size, and (unless explicitly
//! relaxed for development) only connects to publicly routable addresses. The
//! address check runs inside the DNS resolver, so it applies to the address the
//! socket actually uses and cannot be bypassed by a DNS-rebinding race.

use std::{
    error::Error as StdError,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use magentos_domain::{BaseUrlPolicy, ip_is_public, validate_base_url};
use reqwest::{
    RequestBuilder, StatusCode,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{HeaderMap, LINK, RETRY_AFTER},
    redirect,
};
use serde_json::Value;
use url::Url;

use crate::{ProviderError, TrackerContext};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
const MAX_PROVIDER_MESSAGE_CHARS: usize = 200;

/// HTTP client and `base_url` policy used by tracker adapters.
#[derive(Clone)]
pub struct TrackerHttp {
    client: reqwest::Client,
    policy: BaseUrlPolicy,
}

impl TrackerHttp {
    /// Builds a transport that enforces `policy` on hosts and addresses.
    pub fn new(policy: BaseUrlPolicy) -> Self {
        let mut builder = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("magentos/", env!("CARGO_PKG_VERSION")));
        if !policy.allow_private_hosts {
            builder = builder.dns_resolver(Arc::new(PublicOnlyResolver));
        }
        Self {
            client: builder
                .build()
                .expect("the tracker HTTP client configuration must be valid"),
            policy,
        }
    }

    /// Starts a `GET` request.
    pub(crate) fn get(&self, url: Url) -> RequestBuilder {
        self.client.get(url)
    }

    /// Starts a `POST` request.
    pub(crate) fn post(&self, url: Url) -> RequestBuilder {
        self.client.post(url)
    }

    /// Starts a `PATCH` request.
    pub(crate) fn patch(&self, url: Url) -> RequestBuilder {
        self.client.patch(url)
    }

    /// Starts a `DELETE` request.
    pub(crate) fn delete(&self, url: Url) -> RequestBuilder {
        self.client.delete(url)
    }

    /// Starts a `PUT` request.
    pub(crate) fn put(&self, url: Url) -> RequestBuilder {
        self.client.put(url)
    }

    /// Resolves the API root: the connection's `base_url`, else `default`.
    ///
    /// The result is validated against the transport's policy even though the
    /// same check ran when the connection was registered, because the stored
    /// configuration is not trusted to still satisfy it.
    pub(crate) fn api_root(
        &self,
        context: &TrackerContext,
        default: &str,
    ) -> Result<Url, ProviderError> {
        let configured = context.setting("base_url").unwrap_or(default);
        Ok(validate_base_url(configured, self.policy)?)
    }

    /// Sends a request and returns the successful response, or a classified error.
    pub(crate) async fn send(
        &self,
        request: RequestBuilder,
    ) -> Result<ProviderResponse, ProviderError> {
        self.send_accepting(request, &[]).await
    }

    /// Like [`send`](Self::send), but returns the statuses in `accepted` as
    /// responses instead of errors.
    ///
    /// For operations where a refusal is an expected outcome the caller
    /// interprets, such as a merge the provider declines.
    pub(crate) async fn send_accepting(
        &self,
        request: RequestBuilder,
        accepted: &[StatusCode],
    ) -> Result<ProviderResponse, ProviderError> {
        let mut response = request.send().await.map_err(network_error)?;
        let status = response.status();
        let headers = response.headers().clone();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network_error)? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(ProviderError::Upstream(
                    "the response body is too large".into(),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() && !accepted.contains(&status) {
            return Err(classify(status, &headers, &body));
        }
        Ok(ProviderResponse {
            status,
            headers,
            body,
        })
    }
}

fn network_error(error: reqwest::Error) -> ProviderError {
    // The URL names the tracker host and path; drop it from the error chain.
    ProviderError::Network(error.without_url())
}

/// A successful tracker response.
pub(crate) struct ProviderResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl ProviderResponse {
    /// Returns the HTTP status the provider answered with.
    pub(crate) fn status(&self) -> StatusCode {
        self.status
    }

    /// Returns the provider's own explanation, bounded in length, if it gave one.
    pub(crate) fn message(&self) -> Option<String> {
        provider_message(&self.body)
    }

    /// Parses the body as JSON.
    pub(crate) fn json(&self) -> Result<Value, ProviderError> {
        serde_json::from_slice(&self.body)
            .map_err(|_| ProviderError::Upstream("the response body is not valid JSON".into()))
    }

    /// Reports whether an RFC 8288 `Link` header advertises a next page.
    pub(crate) fn has_next_link(&self) -> bool {
        self.headers
            .get_all(LINK)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .any(|value| {
                value
                    .split(',')
                    .any(|link| link.contains("rel=\"next\"") || link.contains("rel=next"))
            })
    }
}

/// Maps a failure status to the error callers should see.
pub(crate) fn classify(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> ProviderError {
    match status.as_u16() {
        401 => ProviderError::Unauthorized,
        429 => ProviderError::RateLimited {
            retry_after: retry_after(headers),
        },
        403 if is_rate_limited(headers) => ProviderError::RateLimited {
            retry_after: retry_after(headers),
        },
        403 => ProviderError::Forbidden,
        404 | 410 => ProviderError::NotFound,
        400 | 422 => ProviderError::InvalidRequest(match provider_message(body) {
            Some(message) => format!("the provider rejected the request: {message}"),
            None => "the provider rejected the request".to_owned(),
        }),
        code if code >= 500 => ProviderError::Upstream(format!("status {code}")),
        code => ProviderError::Upstream(format!("unexpected status {code}")),
    }
}

/// GitHub-style primary and secondary limits both arrive as `403`.
fn is_rate_limited(headers: &HeaderMap) -> bool {
    headers.contains_key(RETRY_AFTER)
        || headers
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim() == "0")
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    if let Some(seconds) = headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return Some(Duration::from_secs(seconds));
    }
    let reset = headers
        .get("x-ratelimit-reset")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(reset.saturating_sub(now)))
}

fn provider_message(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let message = value.get("message")?.as_str()?;
    Some(message.chars().take(MAX_PROVIDER_MESSAGE_CHARS).collect())
}

/// Resolves host names but only returns publicly routable addresses.
struct PublicOnlyResolver;

impl Resolve for PublicOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|address| ip_is_public(address.ip()))
                .collect();
            if addresses.is_empty() {
                let refusal: Box<dyn StdError + Send + Sync> =
                    "the host resolves only to non-public addresses".into();
                return Err(refusal);
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use magentos_domain::BaseUrlPolicy;
    use reqwest::{
        StatusCode,
        header::{HeaderMap, HeaderValue},
    };

    use super::{TrackerHttp, classify};
    use crate::ProviderError;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_static(value));
        }
        map
    }

    #[test]
    fn statuses_map_to_classified_errors() {
        let none = HeaderMap::new();
        assert!(matches!(
            classify(StatusCode::UNAUTHORIZED, &none, b""),
            ProviderError::Unauthorized
        ));
        assert!(matches!(
            classify(StatusCode::FORBIDDEN, &none, b""),
            ProviderError::Forbidden
        ));
        assert!(matches!(
            classify(StatusCode::NOT_FOUND, &none, b""),
            ProviderError::NotFound
        ));
        assert!(matches!(
            classify(StatusCode::BAD_GATEWAY, &none, b""),
            ProviderError::Upstream(_)
        ));
        assert!(matches!(
            classify(StatusCode::FOUND, &none, b""),
            ProviderError::Upstream(_)
        ));
    }

    #[test]
    fn validation_failures_carry_a_bounded_provider_message() {
        let body = format!(r#"{{"message":"{}"}}"#, "x".repeat(500));

        let error = classify(
            StatusCode::UNPROCESSABLE_ENTITY,
            &HeaderMap::new(),
            body.as_bytes(),
        );

        let ProviderError::InvalidRequest(message) = error else {
            panic!("expected an invalid request");
        };
        assert!(message.len() < 300, "{}", message.len());
    }

    #[test]
    fn rate_limits_are_detected_with_their_wait() {
        let throttled = classify(
            StatusCode::TOO_MANY_REQUESTS,
            &headers(&[("retry-after", "7")]),
            b"",
        );
        assert!(matches!(
            throttled,
            ProviderError::RateLimited { retry_after: Some(wait) } if wait == Duration::from_secs(7)
        ));

        let secondary = classify(
            StatusCode::FORBIDDEN,
            &headers(&[("retry-after", "60")]),
            b"",
        );
        assert!(matches!(secondary, ProviderError::RateLimited { .. }));

        let exhausted = classify(
            StatusCode::FORBIDDEN,
            &headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1")]),
            b"",
        );
        assert!(matches!(
            exhausted,
            ProviderError::RateLimited { retry_after: Some(wait) } if wait == Duration::ZERO
        ));

        let plain = classify(
            StatusCode::FORBIDDEN,
            &headers(&[("x-ratelimit-remaining", "4999")]),
            b"",
        );
        assert!(matches!(plain, ProviderError::Forbidden));
    }

    #[tokio::test]
    async fn the_strict_transport_refuses_hosts_that_resolve_to_private_addresses() {
        let http = TrackerHttp::new(BaseUrlPolicy::default());

        let error = http
            .send(http.get("http://localhost:9/".parse().unwrap()))
            .await
            .map(|_| ())
            .unwrap_err();

        assert!(matches!(error, ProviderError::Network(_)), "{error:?}");
        assert!(
            format!("{error:?}").contains("non-public addresses"),
            "{error:?}"
        );
    }
}
