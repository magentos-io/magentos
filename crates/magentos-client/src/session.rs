//! Signing in at the identity service, and staying signed in.
//!
//! A sign-in, through the browser ([`login_url`] then [`redeem_code`]) or a
//! device code ([`start_device`] then [`poll_device`]), ends with a session
//! token (`mis_…`). A [`Session`] trades it for short-lived access tokens as
//! they expire. Each trade replaces the session token, and the old one stops
//! working, so the session hands every new one to its [`SessionStore`] at
//! once: a session token that is not saved signs its person out.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use magentos_contracts::{
    AUTHORIZATION_CODE_GRANT, DEVICE_CODE_GRANT, DeviceSignInResponse,
    ListIdentityProvidersResponse, REFRESH_TOKEN_GRANT, TokenResponse,
};
use rand::{Rng, distributions::Alphanumeric};
use reqwest::StatusCode;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use url::Url;

use crate::error::ApiError;

/// How long before an access token expires the session replaces it, so a
/// request never leaves with one about to lapse.
const REFRESH_MARGIN: Duration = Duration::from_secs(30);

/// Where a session keeps its session token between runs.
pub trait SessionStore: Send + Sync {
    /// Keeps `refresh_token`, which replaced the one kept before.
    fn save(&self, refresh_token: &str) -> std::io::Result<()>;
}

/// A store that keeps nothing, for a session that lives as long as the
/// process.
pub struct Ephemeral;

impl SessionStore for Ephemeral {
    fn save(&self, _refresh_token: &str) -> std::io::Result<()> {
        Ok(())
    }
}

struct State {
    refresh_token: String,
    access: Option<(String, Instant)>,
}

/// A signed-in person: their session token, and the access token it last
/// gave. Share it in an `Arc`; one refresh runs at a time.
pub struct Session {
    base_url: Url,
    http: reqwest::Client,
    store: Arc<dyn SessionStore>,
    state: Mutex<State>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Session")
            .field("base_url", &self.base_url.as_str())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// The session of `refresh_token` at the API of `base_url`, which
    /// forwards `/identity` to the identity service.
    pub fn new(
        http: reqwest::Client,
        base_url: &Url,
        refresh_token: impl Into<String>,
        store: Arc<dyn SessionStore>,
    ) -> Self {
        Self {
            base_url: with_trailing_slash(base_url),
            http,
            store,
            state: Mutex::new(State {
                refresh_token: refresh_token.into(),
                access: None,
            }),
        }
    }

    /// The session a sign-in just started, with the access token it gave.
    /// Saves its session token first.
    pub fn signed_in(
        http: reqwest::Client,
        base_url: &Url,
        tokens: TokenResponse,
        store: Arc<dyn SessionStore>,
    ) -> Result<Self, ApiError> {
        let refresh_token = tokens
            .refresh_token
            .ok_or_else(|| ApiError::validation("the sign-in gave no session token"))?;
        store.save(&refresh_token).map_err(unsaved)?;
        let session = Self::new(http, base_url, refresh_token, store);
        session
            .state
            .try_lock()
            .expect("a new session is not shared yet")
            .access = Some((tokens.access_token, expiry(tokens.expires_in)));
        Ok(session)
    }

    /// An access token valid for at least [`REFRESH_MARGIN`], from the
    /// identity service when the last one is about to expire.
    pub async fn access_token(&self) -> Result<String, ApiError> {
        let mut state = self.state.lock().await;
        if let Some((token, expires)) = &state.access
            && Instant::now() + REFRESH_MARGIN < *expires
        {
            return Ok(token.clone());
        }
        let tokens: TokenResponse = token_request(
            &self.http,
            &self.base_url,
            &[
                ("grant_type", REFRESH_TOKEN_GRANT),
                ("refresh_token", &state.refresh_token),
            ],
        )
        .await?;
        let refresh_token = tokens
            .refresh_token
            .ok_or_else(|| ApiError::validation("the refresh gave no session token"))?;
        // The previous token no longer works: keep the new one before use.
        self.store.save(&refresh_token).map_err(unsaved)?;
        state.refresh_token = refresh_token;
        state.access = Some((tokens.access_token.clone(), expiry(tokens.expires_in)));
        Ok(tokens.access_token)
    }

    /// Ends the session at the identity service.
    pub async fn logout(&self) -> Result<(), ApiError> {
        let state = self.state.lock().await;
        let response = self
            .http
            .post(identity_url(&self.base_url, "logout"))
            .form(&[("refresh_token", state.refresh_token.as_str())])
            .send()
            .await
            .map_err(|error| ApiError::unreachable(error.is_timeout()))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(oauth_error(response).await)
        }
    }
}

fn expiry(expires_in: u64) -> Instant {
    Instant::now() + Duration::from_secs(expires_in)
}

fn unsaved(error: std::io::Error) -> ApiError {
    ApiError::validation(format!("the new session token could not be saved: {error}"))
}

fn with_trailing_slash(base_url: &Url) -> Url {
    let mut base_url = base_url.clone();
    if !base_url.path().ends_with('/') {
        let path = format!("{}/", base_url.path());
        base_url.set_path(&path);
    }
    base_url
}

fn identity_url(base_url: &Url, path: &str) -> Url {
    with_trailing_slash(base_url)
        .join(&format!("identity/v1/{path}"))
        .expect("relative identity paths always join")
}

/// An OAuth error answer (RFC 6749 section 5.2).
#[derive(Deserialize)]
struct OAuthErrorBody {
    error: String,
    error_description: Option<String>,
}

/// An OAuth error as an [`ApiError`]: its code upper-cased, such as
/// `INVALID_GRANT` or `AUTHORIZATION_PENDING`.
async fn oauth_error(response: reqwest::Response) -> ApiError {
    let status = response.status();
    let body = match response.bytes().await {
        Ok(body) => body,
        Err(error) => return ApiError::unreachable(error.is_timeout()),
    };
    match serde_json::from_slice::<OAuthErrorBody>(&body) {
        Ok(body) => ApiError {
            message: body.error_description.unwrap_or_else(|| body.error.clone()),
            code: body.error.to_ascii_uppercase(),
            retryable: status.is_server_error(),
            http_status: Some(status.as_u16()),
            retry_after_seconds: None,
            idempotency_key: None,
        },
        Err(_) => ApiError::undecodable(status, "no OAuth error"),
    }
}

async fn token_request<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    base_url: &Url,
    form: &[(&str, &str)],
) -> Result<T, ApiError> {
    let response = http
        .post(identity_url(base_url, "token"))
        .form(form)
        .send()
        .await
        .map_err(|error| ApiError::unreachable(error.is_timeout()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(oauth_error(response).await);
    }
    response.json().await.map_err(|_| {
        ApiError::undecodable(status, "a token answer this client does not understand")
    })
}

/// A PKCE verifier and its S256 challenge (RFC 7636).
#[derive(Clone, Debug)]
pub struct Pkce {
    /// Kept by the client, sent when it redeems the code.
    pub verifier: String,
    /// Sent when the sign-in starts.
    pub challenge: String,
}

impl Pkce {
    /// A fresh random pair.
    pub fn new() -> Self {
        let verifier: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(64)
            .map(char::from)
            .collect();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

/// A random value for the `state` of a sign-in.
pub fn random_state() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

/// `GET /identity/v1/providers`: where people may sign in.
pub async fn list_providers(
    http: &reqwest::Client,
    base_url: &Url,
) -> Result<ListIdentityProvidersResponse, ApiError> {
    let response = http
        .get(identity_url(base_url, "providers"))
        .send()
        .await
        .map_err(|error| ApiError::unreachable(error.is_timeout()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(ApiError::from_response(response).await);
    }
    response.json().await.map_err(|_| {
        ApiError::undecodable(status, "a provider list this client does not understand")
    })
}

/// Where to send the browser to sign in through provider `slug`; the
/// service sends it back to `redirect_uri` with a code and `state`.
pub fn login_url(base_url: &Url, slug: &str, redirect_uri: &str, pkce: &Pkce, state: &str) -> Url {
    let mut url = identity_url(base_url, &format!("login/{slug}"));
    url.query_pairs_mut()
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url
}

/// Redeems the one-time code a browser sign-in brought back.
pub async fn redeem_code(
    http: &reqwest::Client,
    base_url: &Url,
    code: &str,
    pkce: &Pkce,
    redirect_uri: &str,
) -> Result<TokenResponse, ApiError> {
    token_request(
        http,
        base_url,
        &[
            ("grant_type", AUTHORIZATION_CODE_GRANT),
            ("code", code),
            ("code_verifier", &pkce.verifier),
            ("redirect_uri", redirect_uri),
        ],
    )
    .await
}

/// Starts a device sign-in: the codes to show and to poll with.
pub async fn start_device(
    http: &reqwest::Client,
    base_url: &Url,
) -> Result<DeviceSignInResponse, ApiError> {
    let response = http
        .post(identity_url(base_url, "device/authorize"))
        .send()
        .await
        .map_err(|error| ApiError::unreachable(error.is_timeout()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(oauth_error(response).await);
    }
    response
        .json()
        .await
        .map_err(|_| ApiError::undecodable(status, "device codes this client does not understand"))
}

/// What one poll of a device sign-in found.
#[derive(Debug)]
pub enum DevicePoll {
    /// The person has not signed in yet: poll again after the interval.
    Pending,
    /// Polled too often: wait 5 seconds more between polls from now on.
    SlowDown,
    /// Signed in.
    SignedIn(TokenResponse),
}

/// Polls a device sign-in once. A refusal or expiry is an error whose code
/// is `ACCESS_DENIED` or `EXPIRED_TOKEN`.
pub async fn poll_device(
    http: &reqwest::Client,
    base_url: &Url,
    device_code: &str,
) -> Result<DevicePoll, ApiError> {
    match token_request(
        http,
        base_url,
        &[
            ("grant_type", DEVICE_CODE_GRANT),
            ("device_code", device_code),
        ],
    )
    .await
    {
        Ok(tokens) => Ok(DevicePoll::SignedIn(tokens)),
        Err(error) if error.http_status == Some(StatusCode::BAD_REQUEST.as_u16()) => {
            match error.code.as_str() {
                "AUTHORIZATION_PENDING" => Ok(DevicePoll::Pending),
                "SLOW_DOWN" => Ok(DevicePoll::SlowDown),
                _ => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use url::Url;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_string_contains, method, path},
    };

    use super::{Pkce, Session, SessionStore, login_url};

    #[derive(Default)]
    struct Kept(Mutex<Vec<String>>);

    impl SessionStore for Kept {
        fn save(&self, refresh_token: &str) -> std::io::Result<()> {
            self.0.lock().unwrap().push(refresh_token.to_owned());
            Ok(())
        }
    }

    #[test]
    fn a_login_url_carries_the_pkce_challenge() {
        let pkce = Pkce::new();
        assert_eq!(pkce.challenge.len(), 43);
        let url = login_url(
            &Url::parse("http://127.0.0.1:8080/base").unwrap(),
            "dex",
            "http://127.0.0.1:5000/callback",
            &pkce,
            "s",
        );
        assert_eq!(url.path(), "/base/identity/v1/login/dex");
        assert!(url.query().unwrap().contains(&pkce.challenge));
        assert!(url.query().unwrap().contains("code_challenge_method=S256"));
    }

    #[tokio::test]
    async fn a_session_refreshes_once_per_access_token_and_keeps_each_new_session_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/identity/v1/token"))
            .and(body_string_contains("refresh_token=mis_first"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "access-1", "token_type": "Bearer", "expires_in": 300,
                "refresh_token": "mis_second",
            })))
            .expect(1)
            .mount(&server)
            .await;
        let kept = Arc::new(Kept::default());
        let session = Session::new(
            reqwest::Client::new(),
            &Url::parse(&server.uri()).unwrap(),
            "mis_first",
            kept.clone(),
        );

        assert_eq!(session.access_token().await.unwrap(), "access-1");
        assert_eq!(session.access_token().await.unwrap(), "access-1");
        assert_eq!(*kept.0.lock().unwrap(), ["mis_second"]);
    }

    #[tokio::test]
    async fn an_ended_session_reports_the_oauth_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/identity/v1/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "the session ended; sign in again",
            })))
            .mount(&server)
            .await;
        let session = Session::new(
            reqwest::Client::new(),
            &Url::parse(&server.uri()).unwrap(),
            "mis_gone",
            Arc::new(Kept::default()),
        );

        let error = session.access_token().await.unwrap_err();
        assert_eq!(error.code, "INVALID_GRANT");
        assert_eq!(error.message, "the session ended; sign in again");
    }
}
