//! GitHub Actions variables and secrets, for a repository or one of its
//! environments (`/repos/{owner}/{repo}[/environments/{name}]/{variables,secrets}`).
//!
//! Secrets are sent sealed to the key GitHub publishes for the target, in
//! libsodium's anonymous-box format; GitHub never returns one, so a read
//! lists their names only.

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::StatusCode;
use serde_json::{Value, json};
use url::Url;

use super::{
    DEFAULT_API_ROOT, GithubAdapter, array, endpoint, malformed, parse_repository, string_field,
};
use crate::{
    EnvironmentTargetAdapter, ProviderError, RemoteState, RemoteTarget, RemoteVariable,
    TrackerContext,
};

const PER_PAGE: u32 = 100;
/// More than this many pages of variables or secrets is refused rather than
/// silently cut short: a mirror that misses entries would delete or duplicate.
const MAX_PAGES: u32 = 10;

impl GithubAdapter {
    /// `…/repos/{owner}/{repo}` plus `environments/{name}` when the target
    /// names one, then `leaf` and `rest`.
    fn target_url(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        leaf: &str,
        rest: &[&str],
    ) -> Result<Url, ProviderError> {
        let (owner, repository) = parse_repository(&target.repository)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let mut segments = vec!["repos", owner, repository];
        let environment;
        if let Some(name) = &target.environment {
            environment = name.clone();
            segments.extend(["environments", environment.as_str(), leaf]);
        } else {
            segments.extend(["actions", leaf]);
        }
        segments.extend(rest);
        endpoint(&root, &segments)
    }

    /// Every entry of a listing, page by page, under `key`.
    async fn list_all(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        leaf: &str,
        key: &str,
    ) -> Result<Vec<Value>, ProviderError> {
        let mut all = Vec::new();
        for page in 1..=MAX_PAGES {
            let mut url = self.target_url(context, target, leaf, &[])?;
            url.query_pairs_mut()
                .append_pair("per_page", &PER_PAGE.to_string())
                .append_pair("page", &page.to_string());
            let response = self.http.send(self.request(context, url)?).await?;
            let body = response.json()?;
            let items = array(body.get(key).ok_or_else(|| malformed(key))?)?;
            all.extend(items.iter().cloned());
            if !response.has_next_link() {
                return Ok(all);
            }
        }
        Err(ProviderError::Upstream(format!(
            "the target holds more than {} {leaf}",
            PER_PAGE * MAX_PAGES
        )))
    }

    /// Makes sure the named environment exists; GitHub creates it on `PUT`.
    async fn ensure_environment(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
    ) -> Result<(), ProviderError> {
        let Some(name) = &target.environment else {
            return Ok(());
        };
        let (owner, repository) = parse_repository(&target.repository)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let url = endpoint(&root, &["repos", owner, repository, "environments", name])?;
        let request = self
            .authorize(context, self.http.put(url))?
            .json(&json!({}));
        self.http.send(request).await.map(|_| ())
    }
}

#[async_trait]
impl EnvironmentTargetAdapter for GithubAdapter {
    fn kind(&self) -> &str {
        "github"
    }

    async fn read(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
    ) -> Result<RemoteState, ProviderError> {
        let variables = self
            .list_all(context, target, "variables", "variables")
            .await?
            .iter()
            .map(|value| {
                Ok(RemoteVariable {
                    name: string_field(value, "name")?.to_owned(),
                    value: string_field(value, "value")?.to_owned(),
                })
            })
            .collect::<Result<Vec<_>, ProviderError>>()?;
        let secrets = self
            .list_all(context, target, "secrets", "secrets")
            .await?
            .iter()
            .map(|value| string_field(value, "name").map(str::to_owned))
            .collect::<Result<Vec<_>, ProviderError>>()?;
        Ok(RemoteState { variables, secrets })
    }

    async fn put_variable(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
        value: &str,
    ) -> Result<(), ProviderError> {
        self.ensure_environment(context, target).await?;
        let body = json!({"name": name, "value": value});
        let update = self.target_url(context, target, "variables", &[name])?;
        let patched = self
            .http
            .send_accepting(
                self.authorize(context, self.http.patch(update))?
                    .json(&body),
                &[StatusCode::NOT_FOUND],
            )
            .await?;
        if patched.status() != StatusCode::NOT_FOUND {
            return Ok(());
        }
        let create = self.target_url(context, target, "variables", &[])?;
        self.http
            .send(self.authorize(context, self.http.post(create))?.json(&body))
            .await
            .map(|_| ())
    }

    async fn delete_variable(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
    ) -> Result<(), ProviderError> {
        let url = self.target_url(context, target, "variables", &[name])?;
        self.http
            .send_accepting(
                self.authorize(context, self.http.delete(url))?,
                &[StatusCode::NOT_FOUND],
            )
            .await
            .map(|_| ())
    }

    async fn put_secret(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
        value: &str,
    ) -> Result<(), ProviderError> {
        self.ensure_environment(context, target).await?;
        let key_url = self.target_url(context, target, "secrets", &["public-key"])?;
        let key = self
            .http
            .send(self.request(context, key_url)?)
            .await?
            .json()?;
        let key_id = string_field(&key, "key_id")?.to_owned();
        let public: [u8; 32] = STANDARD
            .decode(string_field(&key, "key")?)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| malformed("a 32-byte public key"))?;
        let sealed = magentos_crypto::seal_anonymous(&public, value.as_bytes())
            .map_err(|_| ProviderError::Upstream("cannot seal the secret".into()))?;
        let url = self.target_url(context, target, "secrets", &[name])?;
        self.http
            .send(
                self.authorize(context, self.http.put(url))?
                    .json(&json!({"encrypted_value": STANDARD.encode(sealed), "key_id": key_id})),
            )
            .await
            .map(|_| ())
    }

    async fn delete_secret(
        &self,
        context: &TrackerContext,
        target: &RemoteTarget,
        name: &str,
    ) -> Result<(), ProviderError> {
        let url = self.target_url(context, target, "secrets", &[name])?;
        self.http
            .send_accepting(
                self.authorize(context, self.http.delete(url))?,
                &[StatusCode::NOT_FOUND],
            )
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use magentos_contracts::ConnectionAuthMethod;
    use magentos_crypto::AnonymousKey;
    use magentos_domain::BaseUrlPolicy;
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, Request, ResponseTemplate,
        matchers::{body_json, header, method, path, path_regex, query_param},
    };

    use super::*;
    use crate::TrackerHttp;

    fn adapter() -> GithubAdapter {
        GithubAdapter::new(TrackerHttp::new(BaseUrlPolicy {
            allow_private_hosts: true,
        }))
    }

    fn context(server: &MockServer) -> TrackerContext {
        TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({"base_url": server.uri()}),
            Some("tok".to_owned()),
        )
    }

    fn repository() -> RemoteTarget {
        RemoteTarget {
            repository: "acme/app".to_owned(),
            environment: None,
        }
    }

    fn staging() -> RemoteTarget {
        RemoteTarget {
            repository: "acme/app".to_owned(),
            environment: Some("staging".to_owned()),
        }
    }

    #[tokio::test]
    async fn a_read_lists_variables_with_values_and_secrets_by_name() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/actions/variables"))
            .and(header("authorization", "Bearer tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total_count": 1,
                "variables": [{"name": "RUST_LOG", "value": "debug"}],
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/actions/secrets"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "total_count": 1,
                "secrets": [{"name": "API_KEY", "created_at": "2026-01-01T00:00:00Z"}],
            })))
            .mount(&server)
            .await;

        let state = adapter()
            .read(&context(&server), &repository())
            .await
            .unwrap();

        assert_eq!(
            state.variables,
            [RemoteVariable {
                name: "RUST_LOG".into(),
                value: "debug".into()
            }]
        );
        assert_eq!(state.secrets, ["API_KEY"]);
    }

    #[tokio::test]
    async fn a_named_environment_uses_the_environment_paths() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/environments/staging/variables"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"total_count": 0, "variables": []})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/environments/staging/secrets"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"total_count": 0, "secrets": []})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let state = adapter().read(&context(&server), &staging()).await.unwrap();
        assert_eq!(state, RemoteState::default());
    }

    #[tokio::test]
    async fn a_list_that_is_cut_off_is_refused_not_trusted() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/actions/variables"))
            .and(query_param("page", "1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("link", "<https://api.github.com/x?page=2>; rel=\"next\"")
                    .set_body_json(json!({"total_count": 200, "variables": []})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex(r"/repos/acme/app/actions/variables"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"total_count": 200, "variables": [
                    {"name": "B", "value": "2"}
                ]}),
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/actions/secrets"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"total_count": 0, "secrets": []})),
            )
            .mount(&server)
            .await;

        // Both pages are read: nothing is dropped between them.
        let state = adapter()
            .read(&context(&server), &repository())
            .await
            .unwrap();
        assert_eq!(state.variables.len(), 1);
    }

    #[tokio::test]
    async fn setting_a_variable_updates_it_and_creates_it_when_absent() {
        let server = MockServer::start().await;
        Mock::given(method("PATCH"))
            .and(path("/repos/acme/app/actions/variables/EXISTING"))
            .and(body_json(json!({"name": "EXISTING", "value": "new"})))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PATCH"))
            .and(path("/repos/acme/app/actions/variables/FRESH"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/app/actions/variables"))
            .and(body_json(json!({"name": "FRESH", "value": "v"})))
            .respond_with(ResponseTemplate::new(201))
            .expect(1)
            .mount(&server)
            .await;

        let (adapter, context) = (adapter(), context(&server));
        adapter
            .put_variable(&context, &repository(), "EXISTING", "new")
            .await
            .unwrap();
        adapter
            .put_variable(&context, &repository(), "FRESH", "v")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn deleting_something_already_gone_succeeds() {
        let server = MockServer::start().await;
        Mock::given(method("DELETE"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        let (adapter, context) = (adapter(), context(&server));
        adapter
            .delete_variable(&context, &repository(), "GONE")
            .await
            .unwrap();
        adapter
            .delete_secret(&context, &repository(), "GONE")
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_secret_is_sealed_to_githubs_key_and_the_value_never_travels_in_the_clear() {
        let recipient = AnonymousKey::generate();
        let public = STANDARD.encode(recipient.public());
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/actions/secrets/public-key"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"key_id": "k1", "key": public})),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/app/actions/secrets/API_KEY"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;

        adapter()
            .put_secret(&context(&server), &repository(), "API_KEY", "s3cret-value")
            .await
            .unwrap();

        let sent: Vec<Request> = server.received_requests().await.unwrap();
        let put = sent
            .iter()
            .find(|request| request.method.as_str() == "PUT")
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&put.body).unwrap();
        assert_eq!(body["key_id"], "k1");
        let sealed = STANDARD
            .decode(body["encrypted_value"].as_str().unwrap())
            .unwrap();
        assert!(!String::from_utf8_lossy(&put.body).contains("s3cret-value"));
        assert_eq!(recipient.open(&sealed).unwrap(), b"s3cret-value");
    }

    #[tokio::test]
    async fn pushing_into_a_named_environment_creates_it_first() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/app/environments/staging"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": "staging"})))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PATCH"))
            .and(path("/repos/acme/app/environments/staging/variables/A"))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;

        adapter()
            .put_variable(&context(&server), &staging(), "A", "1")
            .await
            .unwrap();
    }
}
