//! OpenBao (and Vault, which speaks the same API) as the [`SecretStore`]: a
//! KV version 2 mount holds one entry per secret, `{"value": "..."}`.
//!
//! The deployment's operator sets the URL and the login, never a connection
//! owner, so the host may be private. Magentos logs in with AppRole, or a
//! fixed token in development, and keeps the token until it nears expiry or
//! the vault refuses it.

use std::{
    fmt,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use magentos_contracts::{EnvironmentName, SecretName, SecretScope};
use reqwest::{Method, Response, StatusCode, redirect};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::Url;

use crate::secrets::{SecretStore, SecretStoreError, secret_path};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_ERROR_CHARS: usize = 200;

/// How Magentos logs in to OpenBao.
#[derive(Clone)]
pub enum OpenBaoAuth {
    /// A fixed token, for development.
    Token(String),
    /// An AppRole login, whose token is renewed by logging in again.
    AppRole {
        /// The role's id.
        role_id: String,
        /// The role's secret id.
        secret_id: String,
    },
}

impl fmt::Debug for OpenBaoAuth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Token(_) => formatter.write_str("Token(<redacted>)"),
            Self::AppRole { role_id, .. } => formatter
                .debug_struct("AppRole")
                .field("role_id", role_id)
                .field("secret_id", &"<redacted>")
                .finish(),
        }
    }
}

/// Where OpenBao runs and how to reach the secrets' mount.
#[derive(Clone, Debug)]
pub struct OpenBaoSettings {
    /// The server, such as `http://openbao:8200`.
    pub url: Url,
    /// The KV version 2 mount holding the secrets, such as `magentos`.
    pub mount: String,
    /// The namespace, when the mount lives in one.
    pub namespace: Option<String>,
    /// The login.
    pub auth: OpenBaoAuth,
}

/// A token and when to stop using it.
struct Session {
    token: String,
    renew_at: Option<Instant>,
}

/// The OpenBao client.
pub struct OpenBaoStore {
    settings: OpenBaoSettings,
    http: reqwest::Client,
    session: Mutex<Option<Session>>,
}

impl fmt::Debug for OpenBaoStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenBaoStore")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl OpenBaoStore {
    /// A client for `settings`. It logs in on its first call.
    pub fn new(settings: OpenBaoSettings) -> Result<Self, SecretStoreError> {
        let http = reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("magentos/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| SecretStoreError::Upstream(error.to_string()))?;
        Ok(Self {
            settings,
            http,
            session: Mutex::new(None),
        })
    }

    fn url(&self, path: &str) -> String {
        format!(
            "{}/v1/{path}",
            self.settings.url.as_str().trim_end_matches('/')
        )
    }

    /// Sends a request to the mount at `path`, logging in first when needed
    /// and once more when the vault refuses a token it gave.
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Response, SecretStoreError> {
        let url = self.url(&format!("{}/{path}", self.settings.mount));
        let mut retried = false;
        loop {
            let token = self.token().await?;
            let mut request = self
                .http
                .request(method.clone(), &url)
                .header("X-Vault-Token", token);
            if let Some(namespace) = &self.settings.namespace {
                request = request.header("X-Vault-Namespace", namespace);
            }
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request.send().await.map_err(unreachable)?;
            let renewable = matches!(self.settings.auth, OpenBaoAuth::AppRole { .. });
            if response.status() == StatusCode::FORBIDDEN && renewable && !retried {
                *self.session.lock().await = None;
                retried = true;
                continue;
            }
            return Ok(response);
        }
    }

    /// The current token, logging in when there is none or it nears expiry.
    async fn token(&self) -> Result<String, SecretStoreError> {
        let mut session = self.session.lock().await;
        if let Some(current) = session.as_ref()
            && current.renew_at.is_none_or(|at| Instant::now() < at)
        {
            return Ok(current.token.clone());
        }
        let fresh = match &self.settings.auth {
            OpenBaoAuth::Token(token) => Session {
                token: token.clone(),
                renew_at: None,
            },
            OpenBaoAuth::AppRole { role_id, secret_id } => self.login(role_id, secret_id).await?,
        };
        let token = fresh.token.clone();
        *session = Some(fresh);
        Ok(token)
    }

    async fn login(&self, role_id: &str, secret_id: &str) -> Result<Session, SecretStoreError> {
        let mut request = self
            .http
            .post(self.url("auth/approle/login"))
            .json(&json!({"role_id": role_id, "secret_id": secret_id}));
        if let Some(namespace) = &self.settings.namespace {
            request = request.header("X-Vault-Namespace", namespace);
        }
        let response = request.send().await.map_err(unreachable)?;
        let body = expect_json(response).await?;
        let token = body["auth"]["client_token"]
            .as_str()
            .ok_or_else(|| SecretStoreError::Upstream("the login returned no token".into()))?
            .to_owned();
        // Log in again at four fifths of the token's life; zero means it
        // does not expire.
        let renew_at = body["auth"]["lease_duration"]
            .as_u64()
            .filter(|seconds| *seconds > 0)
            .map(|seconds| Instant::now() + Duration::from_secs(seconds) * 4 / 5);
        Ok(Session { token, renew_at })
    }
}

#[async_trait]
impl SecretStore for OpenBaoStore {
    async fn write(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        value: &str,
    ) -> Result<i64, SecretStoreError> {
        let body = json!({"data": {"value": value}});
        let response = self
            .call(
                Method::POST,
                &format!("data/{}", secret_path(scope, environment, name)),
                Some(&body),
            )
            .await?;
        expect_json(response).await?["data"]["version"]
            .as_i64()
            .ok_or_else(|| SecretStoreError::Upstream("the write returned no version".into()))
    }

    async fn read(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
    ) -> Result<Option<String>, SecretStoreError> {
        let response = self
            .call(
                Method::GET,
                &format!("data/{}", secret_path(scope, environment, name)),
                None,
            )
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let body = expect_json(response).await?;
        // A soft-deleted latest version answers with null data.
        match &body["data"]["data"] {
            Value::Null => Ok(None),
            data => data["value"]
                .as_str()
                .map(|value| Some(value.to_owned()))
                .ok_or_else(|| SecretStoreError::Upstream("the entry holds no value".into())),
        }
    }

    async fn delete(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
    ) -> Result<(), SecretStoreError> {
        let response = self
            .call(
                Method::DELETE,
                &format!("metadata/{}", secret_path(scope, environment, name)),
                None,
            )
            .await?;
        if response.status().is_success() || response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Err(failure(response).await)
    }
}

fn unreachable(error: reqwest::Error) -> SecretStoreError {
    // The error names the URL, which holds no secret.
    SecretStoreError::Unavailable(error.without_url().to_string())
}

/// The body of a successful answer, read up to its bound.
async fn expect_json(response: Response) -> Result<Value, SecretStoreError> {
    if !response.status().is_success() {
        return Err(failure(response).await);
    }
    let body = read_bounded(response).await?;
    serde_json::from_slice(&body)
        .map_err(|_| SecretStoreError::Upstream("the answer is not JSON".into()))
}

/// Classifies a refused request by its status, with the vault's own message.
async fn failure(response: Response) -> SecretStoreError {
    let status = response.status();
    let message = read_bounded(response)
        .await
        .ok()
        .and_then(|body| serde_json::from_slice::<Value>(&body).ok())
        .and_then(|body| {
            body["errors"].as_array().map(|errors| {
                errors
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("; ")
            })
        })
        .filter(|message| !message.is_empty())
        .map(|message| message.chars().take(MAX_ERROR_CHARS).collect::<String>())
        .unwrap_or_else(|| status.to_string());
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => SecretStoreError::Denied(message),
        StatusCode::TOO_MANY_REQUESTS => SecretStoreError::Unavailable(message),
        status if status.is_server_error() => SecretStoreError::Unavailable(message),
        _ => SecretStoreError::Upstream(format!("{status}: {message}")),
    }
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, SecretStoreError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unreachable)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(SecretStoreError::Upstream("the answer is too large".into()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{ProjectId, SecretName, SecretScope};
    use serde_json::json;
    use uuid::Uuid;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, header, method, path},
    };

    use super::{OpenBaoAuth, OpenBaoSettings, OpenBaoStore};
    use crate::{SecretStore, SecretStoreError};

    const PROJECT: SecretScope = SecretScope::Project(ProjectId(Uuid::nil()));
    const ENTRY: &str = "/v1/magentos/data/projects/00000000-0000-0000-0000-000000000000/KEY";

    fn name() -> SecretName {
        SecretName::new("KEY").unwrap()
    }

    fn client(server: &MockServer, auth: OpenBaoAuth) -> OpenBaoStore {
        OpenBaoStore::new(OpenBaoSettings {
            url: server.uri().parse().unwrap(),
            mount: "magentos".to_owned(),
            namespace: None,
            auth,
        })
        .unwrap()
    }

    fn approle() -> OpenBaoAuth {
        OpenBaoAuth::AppRole {
            role_id: "role".to_owned(),
            secret_id: "secret".to_owned(),
        }
    }

    async fn login_gives(server: &MockServer, token: &str, times: u64) {
        Mock::given(method("POST"))
            .and(path("/v1/auth/approle/login"))
            .and(body_json(json!({"role_id": "role", "secret_id": "secret"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "auth": {"client_token": token, "lease_duration": 3600}
            })))
            .expect(times)
            .up_to_n_times(1)
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn writes_and_reads_a_value_with_the_approle_token() {
        let server = MockServer::start().await;
        login_gives(&server, "t1", 1).await;
        Mock::given(method("POST"))
            .and(path(ENTRY))
            .and(header("X-Vault-Token", "t1"))
            .and(body_json(json!({"data": {"value": "s3cret"}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"version": 3}})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(ENTRY))
            .and(header("X-Vault-Token", "t1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {"data": {"value": "s3cret"}, "metadata": {"version": 3}}
            })))
            .mount(&server)
            .await;
        let store = client(&server, approle());

        assert_eq!(
            store.write(PROJECT, None, &name(), "s3cret").await.unwrap(),
            3
        );
        assert_eq!(
            store.read(PROJECT, None, &name()).await.unwrap().as_deref(),
            Some("s3cret")
        );
    }

    #[tokio::test]
    async fn a_missing_or_deleted_value_reads_as_none() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(ENTRY))
            .respond_with(ResponseTemplate::new(404).set_body_json(json!({"errors": []})))
            .mount(&server)
            .await;
        let store = client(&server, OpenBaoAuth::Token("dev".into()));
        assert_eq!(store.read(PROJECT, None, &name()).await.unwrap(), None);

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(ENTRY))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {"data": null, "metadata": {"version": 2}}
            })))
            .mount(&server)
            .await;
        let store = client(&server, OpenBaoAuth::Token("dev".into()));
        assert_eq!(store.read(PROJECT, None, &name()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn delete_removes_every_version_and_tolerates_a_missing_one() {
        let server = MockServer::start().await;
        Mock::given(method("DELETE"))
            .and(path(
                "/v1/magentos/metadata/projects/00000000-0000-0000-0000-000000000000/KEY",
            ))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&server)
            .await;
        let store = client(&server, OpenBaoAuth::Token("dev".into()));
        store.delete(PROJECT, None, &name()).await.unwrap();
    }

    #[tokio::test]
    async fn a_refused_token_logs_in_again_once() {
        let server = MockServer::start().await;
        // The first login gives `old`; once it is spent, the next gives `new`.
        login_gives(&server, "old", 1).await;
        Mock::given(method("POST"))
            .and(path("/v1/auth/approle/login"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "auth": {"client_token": "new", "lease_duration": 3600}
            })))
            .with_priority(10)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(ENTRY))
            .and(header("X-Vault-Token", "old"))
            .respond_with(ResponseTemplate::new(403).set_body_json(json!({
                "errors": ["permission denied"]
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(ENTRY))
            .and(header("X-Vault-Token", "new"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {"data": {"value": "v"}}
            })))
            .mount(&server)
            .await;
        let store = client(&server, approle());

        assert_eq!(
            store.read(PROJECT, None, &name()).await.unwrap().as_deref(),
            Some("v")
        );
    }

    #[tokio::test]
    async fn failures_are_classified_without_the_value() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(ENTRY))
            .respond_with(ResponseTemplate::new(503).set_body_json(json!({
                "errors": ["Vault is sealed"]
            })))
            .mount(&server)
            .await;
        let store = client(&server, OpenBaoAuth::Token("dev".into()));
        let error = store
            .write(PROJECT, None, &name(), "do-not-leak")
            .await
            .unwrap_err();
        assert!(matches!(error, SecretStoreError::Unavailable(ref m) if m == "Vault is sealed"));
        assert!(!format!("{error:?}").contains("do-not-leak"));

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(ENTRY))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;
        let store = client(&server, OpenBaoAuth::Token("dev".into()));
        assert!(matches!(
            store.write(PROJECT, None, &name(), "v").await,
            Err(SecretStoreError::Denied(_))
        ));
    }

    #[test]
    fn debug_output_hides_the_credentials() {
        let token = format!("{:?}", OpenBaoAuth::Token("hvs.secret".into()));
        let role = format!(
            "{:?}",
            OpenBaoAuth::AppRole {
                role_id: "role".into(),
                secret_id: "sid-secret".into()
            }
        );
        assert!(!token.contains("hvs.secret"));
        assert!(!role.contains("sid-secret"));
    }

    /// Against a real server: `bao server -dev -dev-root-token-id=root` and
    /// `MAGENTOS_TEST_OPENBAO_URL=http://127.0.0.1:8200`, with a KV version 2
    /// mount at `magentos` (`bao secrets enable -path=magentos kv-v2`). With
    /// `MAGENTOS_TEST_OPENBAO_ROLE_ID` and `MAGENTOS_TEST_OPENBAO_SECRET_ID`,
    /// such as those docker/openbao/bootstrap.sh leaves, it logs in by AppRole.
    #[tokio::test]
    #[ignore = "needs an OpenBao server, see the comment"]
    async fn round_trip_against_openbao() {
        let url = std::env::var("MAGENTOS_TEST_OPENBAO_URL").unwrap();
        let auth = match (
            std::env::var("MAGENTOS_TEST_OPENBAO_ROLE_ID"),
            std::env::var("MAGENTOS_TEST_OPENBAO_SECRET_ID"),
        ) {
            (Ok(role_id), Ok(secret_id)) => OpenBaoAuth::AppRole { role_id, secret_id },
            _ => OpenBaoAuth::Token(
                std::env::var("MAGENTOS_TEST_OPENBAO_TOKEN").unwrap_or_else(|_| "root".into()),
            ),
        };
        let store = OpenBaoStore::new(OpenBaoSettings {
            url: url.parse().unwrap(),
            mount: "magentos".to_owned(),
            namespace: None,
            auth,
        })
        .unwrap();
        let scope = SecretScope::Project(ProjectId(Uuid::new_v4()));

        let first = store.write(scope, None, &name(), "one").await.unwrap();
        let second = store
            .write(scope, None, &name(), "two\nlines")
            .await
            .unwrap();
        assert_eq!(second, first + 1);
        assert_eq!(
            store.read(scope, None, &name()).await.unwrap().as_deref(),
            Some("two\nlines")
        );
        store.delete(scope, None, &name()).await.unwrap();
        assert_eq!(store.read(scope, None, &name()).await.unwrap(), None);
    }
}
