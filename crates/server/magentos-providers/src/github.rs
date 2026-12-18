//! GitHub (github.com and GitHub Enterprise Server) tracker adapter.
//!
//! Issues are addressed as `owner/repo#number`; the `target` of issue listing
//! is `owner/repo`. For GitHub Enterprise Server, set the connection's
//! `base_url` to the REST API root, for example `https://ghe.example.com/api/v3`.
//!
//! The same adapter also serves [`GitHostAdapter`](crate::GitHostAdapter): its
//! branch, pull request, and check operations live in the `host` submodule.

mod environments;
mod host;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use magentos_contracts::{
    NewTrackerIssue, TrackerContainer, TrackerContainerKind, TrackerIssue, TrackerPage,
    TrackerPageRequest, TrackerState,
};
use serde_json::{Value, json};
use url::Url;

use crate::{ProviderError, TrackerAdapter, TrackerContext, TrackerHttp};

const DEFAULT_API_ROOT: &str = "https://api.github.com";
const API_VERSION: &str = "2022-11-28";

/// Reads repositories and issues through the GitHub REST API.
pub struct GithubAdapter {
    http: TrackerHttp,
}

impl GithubAdapter {
    /// Builds an adapter over a shared tracker transport.
    pub fn new(http: TrackerHttp) -> Self {
        Self { http }
    }

    fn request(
        &self,
        context: &TrackerContext,
        url: Url,
    ) -> Result<reqwest::RequestBuilder, ProviderError> {
        self.authorize(context, self.http.get(url))
    }

    /// Adds the connection's credential and the GitHub API headers to a request.
    fn authorize(
        &self,
        context: &TrackerContext,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::RequestBuilder, ProviderError> {
        let secret = context.require_secret()?;
        // Built here, not by `bearer_auth`, because a header it rejects surfaces
        // as a failed send, which reads as "provider unreachable". A credential
        // stored with a line break in it is the usual cause, and the fix is to
        // reconnect, not to retry.
        let mut authorization = reqwest::header::HeaderValue::from_str(&format!("Bearer {secret}"))
            .map_err(|_| {
                ProviderError::InvalidRequest(
                    "the connection's stored credential is not a usable token; \
                     reconnect it with a valid one"
                        .into(),
                )
            })?;
        authorization.set_sensitive(true);
        Ok(request
            .header(reqwest::header::AUTHORIZATION, authorization)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION))
    }
}

#[async_trait]
impl TrackerAdapter for GithubAdapter {
    fn kind(&self) -> &str {
        "github"
    }

    async fn discover(
        &self,
        context: &TrackerContext,
        page: &TrackerPageRequest,
    ) -> Result<TrackerPage<TrackerContainer>, ProviderError> {
        let page_number = page_number(page)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let mut url = endpoint(&root, &["user", "repos"])?;
        url.query_pairs_mut()
            .append_pair("per_page", &page.effective_limit().to_string())
            .append_pair("page", &page_number.to_string())
            .append_pair("sort", "updated");

        let response = self.http.send(self.request(context, url)?).await?;
        let items = array(&response.json()?)?
            .iter()
            .map(container_from_json)
            .collect::<Result<_, _>>()?;
        Ok(TrackerPage {
            items,
            next_cursor: response
                .has_next_link()
                .then(|| (page_number + 1).to_string()),
        })
    }

    async fn list_issues(
        &self,
        context: &TrackerContext,
        target: &str,
        state: Option<TrackerState>,
        page: &TrackerPageRequest,
    ) -> Result<TrackerPage<TrackerIssue>, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        let state = match state {
            None => "all",
            Some(TrackerState::Open) => "open",
            Some(TrackerState::Done) => "closed",
            Some(TrackerState::InProgress) => {
                return Err(ProviderError::Unsupported(
                    "GitHub issues are either open or done; in_progress is not supported".into(),
                ));
            }
        };
        let page_number = page_number(page)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let mut url = endpoint(&root, &["repos", owner, repository, "issues"])?;
        url.query_pairs_mut()
            .append_pair("state", state)
            .append_pair("per_page", &page.effective_limit().to_string())
            .append_pair("page", &page_number.to_string());

        let response = self.http.send(self.request(context, url)?).await?;
        let canonical = format!("{owner}/{repository}");
        let mut items = Vec::new();
        for value in array(&response.json()?)? {
            // GitHub lists pull requests through the issues endpoint.
            if value.get("pull_request").is_some() {
                continue;
            }
            items.push(issue_from_json(&canonical, value)?);
        }
        Ok(TrackerPage {
            items,
            next_cursor: response
                .has_next_link()
                .then(|| (page_number + 1).to_string()),
        })
    }

    async fn get_issue(
        &self,
        context: &TrackerContext,
        external_id: &str,
    ) -> Result<TrackerIssue, ProviderError> {
        let (owner, repository, number) = parse_external_id(external_id)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let number_segment = number.to_string();
        let url = endpoint(
            &root,
            &["repos", owner, repository, "issues", &number_segment],
        )?;

        let response = self.http.send(self.request(context, url)?).await?;
        let value = response.json()?;
        if value.get("pull_request").is_some() {
            return Err(ProviderError::NotFound);
        }
        issue_from_json(&format!("{owner}/{repository}"), &value)
    }

    async fn create_issue(
        &self,
        context: &TrackerContext,
        target: &str,
        issue: &NewTrackerIssue,
    ) -> Result<TrackerIssue, ProviderError> {
        let (owner, repository) = parse_repository(target)?;
        let root = self.http.api_root(context, DEFAULT_API_ROOT)?;
        let url = endpoint(&root, &["repos", owner, repository, "issues"])?;
        let response = self
            .http
            .send(self.authorize(context, self.http.post(url))?.json(&json!({
                "title": issue.title,
                "body": issue.description,
            })))
            .await?;
        issue_from_json(&format!("{owner}/{repository}"), &response.json()?)
    }
}

/// Appends percent-encoded path segments to an API root.
fn endpoint(root: &Url, segments: &[&str]) -> Result<Url, ProviderError> {
    let mut url = root.clone();
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|()| ProviderError::InvalidRequest("base_url cannot be used".into()))?;
        path.pop_if_empty().extend(segments);
    }
    Ok(url)
}

fn page_number(page: &TrackerPageRequest) -> Result<u32, ProviderError> {
    match page.cursor.as_deref() {
        None => Ok(1),
        Some(cursor) => cursor
            .parse::<u32>()
            .ok()
            .filter(|number| *number >= 1)
            .ok_or_else(|| ProviderError::InvalidRequest("the cursor is invalid".into())),
    }
}

/// Splits `owner/repo`, rejecting anything that could alter the request path.
fn parse_repository(target: &str) -> Result<(&str, &str), ProviderError> {
    let invalid = || ProviderError::InvalidRequest("target must look like owner/repo".into());
    let (owner, repository) = target.split_once('/').ok_or_else(invalid)?;
    if !is_name(owner) || !is_name(repository) {
        return Err(invalid());
    }
    Ok((owner, repository))
}

fn is_name(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Splits `owner/repo#number`.
fn parse_external_id(external_id: &str) -> Result<(&str, &str, u64), ProviderError> {
    let invalid =
        || ProviderError::InvalidRequest("external_id must look like owner/repo#number".into());
    let (repository, number) = external_id.rsplit_once('#').ok_or_else(invalid)?;
    let (owner, repository) = parse_repository(repository).map_err(|_| invalid())?;
    let number = number
        .parse::<u64>()
        .ok()
        .filter(|number| *number >= 1)
        .ok_or_else(invalid)?;
    Ok((owner, repository, number))
}

fn array(value: &Value) -> Result<&Vec<Value>, ProviderError> {
    value
        .as_array()
        .ok_or_else(|| malformed("a list of results"))
}

fn malformed(what: &str) -> ProviderError {
    ProviderError::Upstream(format!("the response is missing {what}"))
}

fn string_field<'a>(value: &'a Value, key: &str) -> Result<&'a str, ProviderError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| malformed(key))
}

fn container_from_json(value: &Value) -> Result<TrackerContainer, ProviderError> {
    Ok(TrackerContainer {
        kind: TrackerContainerKind::Repository,
        target: string_field(value, "full_name")?.to_owned(),
        name: string_field(value, "name")?.to_owned(),
        url: value
            .get("html_url")
            .and_then(Value::as_str)
            .map(str::to_owned),
        default_ref: value
            .get("default_branch")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn issue_from_json(repository: &str, value: &Value) -> Result<TrackerIssue, ProviderError> {
    let number = value
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| malformed("number"))?;
    let state = match string_field(value, "state")? {
        "open" => TrackerState::Open,
        "closed" => TrackerState::Done,
        other => {
            return Err(ProviderError::Upstream(format!(
                "unknown issue state {other}"
            )));
        }
    };
    let labels = value
        .get("labels")
        .and_then(Value::as_array)
        .map(|labels| {
            labels
                .iter()
                .filter_map(|label| match label {
                    Value::String(name) => Some(name.clone()),
                    other => other.get("name").and_then(Value::as_str).map(str::to_owned),
                })
                .collect()
        })
        .unwrap_or_default();
    let assignees = value
        .get("assignees")
        .and_then(Value::as_array)
        .map(|users| {
            users
                .iter()
                .filter_map(|user| user.get("login").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let updated = value.get("updated_at").and_then(Value::as_str);

    Ok(TrackerIssue {
        external_id: format!("{repository}#{number}"),
        title: string_field(value, "title")?.to_owned(),
        description: value
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        state,
        url: value
            .get("html_url")
            .and_then(Value::as_str)
            .map(str::to_owned),
        labels,
        assignees,
        updated_at: updated
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|time| time.with_timezone(&Utc)),
        version: updated.map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{
        ConnectionAuthMethod, NewTrackerIssue, TrackerContainerKind, TrackerPageRequest,
        TrackerState,
    };
    use magentos_domain::BaseUrlPolicy;
    use serde_json::{Value, json};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, header, method, path, query_param},
    };

    use super::{GithubAdapter, parse_external_id, parse_repository};
    use crate::{ProviderError, TrackerAdapter, TrackerContext, TrackerHttp};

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

    fn issue_json(number: u64, state: &str) -> Value {
        json!({
            "number": number,
            "title": format!("Issue {number}"),
            "body": null,
            "state": state,
            "html_url": format!("https://github.com/acme/app/issues/{number}"),
            "labels": [{"name": "bug"}, "plain"],
            "assignees": [{"login": "octocat"}],
            "updated_at": "2026-11-01T10:00:00Z",
        })
    }

    #[tokio::test]
    async fn discover_lists_repositories_and_follows_pagination() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/user/repos"))
            .and(header("authorization", "Bearer tok"))
            .and(header("x-github-api-version", "2022-11-28"))
            .and(query_param("per_page", "30"))
            .and(query_param("page", "1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("link", "<https://api.github.com/x?page=2>; rel=\"next\"")
                    .set_body_json(json!([{
                        "full_name": "acme/app",
                        "name": "app",
                        "html_url": "https://github.com/acme/app",
                        "default_branch": "main",
                    }])),
            )
            .mount(&server)
            .await;

        let page = adapter()
            .discover(&context(&server), &TrackerPageRequest::default())
            .await
            .unwrap();

        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].kind, TrackerContainerKind::Repository);
        assert_eq!(page.items[0].target, "acme/app");
        assert_eq!(page.items[0].default_ref.as_deref(), Some("main"));
        assert_eq!(page.next_cursor.as_deref(), Some("2"));
    }

    #[tokio::test]
    async fn the_last_page_has_no_cursor() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/user/repos"))
            .and(query_param("page", "3"))
            .and(query_param("per_page", "5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;

        let page = adapter()
            .discover(
                &context(&server),
                &TrackerPageRequest {
                    limit: Some(5),
                    cursor: Some("3".to_owned()),
                },
            )
            .await
            .unwrap();

        assert!(page.items.is_empty());
        assert_eq!(page.next_cursor, None);
    }

    #[tokio::test]
    async fn list_issues_normalizes_issues_and_skips_pull_requests() {
        let server = MockServer::start().await;
        let mut pull_request = issue_json(2, "open");
        pull_request["pull_request"] = json!({"url": "x"});
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/issues"))
            .and(query_param("state", "closed"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!([issue_json(1, "closed"), pull_request,])),
            )
            .mount(&server)
            .await;

        let page = adapter()
            .list_issues(
                &context(&server),
                "acme/app",
                Some(TrackerState::Done),
                &TrackerPageRequest::default(),
            )
            .await
            .unwrap();

        assert_eq!(page.items.len(), 1);
        let issue = &page.items[0];
        assert_eq!(issue.external_id, "acme/app#1");
        assert_eq!(issue.title, "Issue 1");
        assert_eq!(issue.description, "");
        assert_eq!(issue.state, TrackerState::Done);
        assert_eq!(issue.labels, ["bug", "plain"]);
        assert_eq!(issue.assignees, ["octocat"]);
        assert_eq!(issue.version.as_deref(), Some("2026-11-01T10:00:00Z"));
        assert!(issue.updated_at.is_some());
    }

    #[tokio::test]
    async fn an_unfiltered_listing_asks_for_all_states() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/issues"))
            .and(query_param("state", "all"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;

        adapter()
            .list_issues(
                &context(&server),
                "acme/app",
                None,
                &TrackerPageRequest::default(),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn in_progress_is_unsupported_and_makes_no_request() {
        let server = MockServer::start().await;

        let error = adapter()
            .list_issues(
                &context(&server),
                "acme/app",
                Some(TrackerState::InProgress),
                &TrackerPageRequest::default(),
            )
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::Unsupported(_)), "{error:?}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn get_issue_reads_one_issue() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/issues/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(issue_json(42, "open")))
            .mount(&server)
            .await;

        let issue = adapter()
            .get_issue(&context(&server), "acme/app#42")
            .await
            .unwrap();

        assert_eq!(issue.external_id, "acme/app#42");
        assert_eq!(issue.state, TrackerState::Open);
    }

    #[tokio::test]
    async fn create_issue_opens_one_in_the_repository() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/app/issues"))
            .and(header("authorization", "Bearer tok"))
            .and(body_json(
                json!({"title": "Issue 9", "body": "Make it faster"}),
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(issue_json(9, "open")))
            .expect(1)
            .mount(&server)
            .await;

        let issue = adapter()
            .create_issue(
                &context(&server),
                "acme/app",
                &NewTrackerIssue {
                    title: "Issue 9".to_owned(),
                    description: "Make it faster".to_owned(),
                },
            )
            .await
            .unwrap();

        assert_eq!(issue.external_id, "acme/app#9");
        assert_eq!(issue.state, TrackerState::Open);
    }

    #[tokio::test]
    async fn create_issue_refuses_a_target_that_is_not_a_repository() {
        let server = MockServer::start().await;
        let error = adapter()
            .create_issue(
                &context(&server),
                "acme/app/../x",
                &NewTrackerIssue {
                    title: "Issue".to_owned(),
                    description: String::new(),
                },
            )
            .await
            .unwrap_err();

        assert!(
            matches!(error, ProviderError::InvalidRequest(_)),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_pull_request_is_not_an_issue() {
        let server = MockServer::start().await;
        let mut pull_request = issue_json(7, "open");
        pull_request["pull_request"] = json!({"url": "x"});
        Mock::given(method("GET"))
            .and(path("/repos/acme/app/issues/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(pull_request))
            .mount(&server)
            .await;

        let error = adapter()
            .get_issue(&context(&server), "acme/app#7")
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::NotFound), "{error:?}");
    }

    #[tokio::test]
    async fn provider_failures_are_classified() {
        type Expectation = fn(&ProviderError) -> bool;
        let cases: [(ResponseTemplate, Expectation); 5] = [
            (ResponseTemplate::new(401), |e| {
                matches!(e, ProviderError::Unauthorized)
            }),
            (ResponseTemplate::new(404), |e| {
                matches!(e, ProviderError::NotFound)
            }),
            (
                ResponseTemplate::new(403)
                    .insert_header("x-ratelimit-remaining", "0")
                    .insert_header("retry-after", "11"),
                |e| matches!(e, ProviderError::RateLimited { retry_after: Some(wait) } if wait.as_secs() == 11),
            ),
            (ResponseTemplate::new(503), |e| {
                matches!(e, ProviderError::Upstream(_))
            }),
            (
                ResponseTemplate::new(200).set_body_string("not json"),
                |e| matches!(e, ProviderError::Upstream(_)),
            ),
        ];

        for (template, expected) in cases {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(template)
                .mount(&server)
                .await;

            let error = adapter()
                .get_issue(&context(&server), "acme/app#1")
                .await
                .unwrap_err();

            assert!(expected(&error), "{error:?}");
        }
    }

    #[tokio::test]
    async fn redirects_are_never_followed() {
        let server = MockServer::start().await;
        let elsewhere = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("location", elsewhere.uri().as_str()),
            )
            .mount(&server)
            .await;

        let error = adapter()
            .get_issue(&context(&server), "acme/app#1")
            .await
            .unwrap_err();

        assert!(matches!(error, ProviderError::Upstream(_)), "{error:?}");
        assert!(elsewhere.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_connection_without_a_credential_is_rejected_before_any_request() {
        let server = MockServer::start().await;
        let context = TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({"base_url": server.uri()}),
            None,
        );

        let error = adapter()
            .discover(&context, &TrackerPageRequest::default())
            .await
            .unwrap_err();

        assert!(
            matches!(error, ProviderError::InvalidRequest(_)),
            "{error:?}"
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_strict_transport_rejects_private_base_urls_at_call_time() {
        let strict = GithubAdapter::new(TrackerHttp::new(BaseUrlPolicy::default()));
        let context = TrackerContext::new(
            ConnectionAuthMethod::PersonalAccessToken,
            json!({"base_url": "https://169.254.169.254"}),
            Some("tok".to_owned()),
        );

        let error = strict
            .discover(&context, &TrackerPageRequest::default())
            .await
            .unwrap_err();

        assert!(
            matches!(error, ProviderError::InvalidBaseUrl(_)),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn invalid_cursors_are_rejected() {
        let server = MockServer::start().await;

        for cursor in ["0", "abc", "-1"] {
            let error = adapter()
                .discover(
                    &context(&server),
                    &TrackerPageRequest {
                        limit: None,
                        cursor: Some(cursor.to_owned()),
                    },
                )
                .await
                .unwrap_err();

            assert!(
                matches!(error, ProviderError::InvalidRequest(_)),
                "{cursor}"
            );
        }
    }

    #[test]
    fn targets_must_be_plain_owner_and_repository_names() {
        assert_eq!(parse_repository("acme/app").unwrap(), ("acme", "app"));
        assert_eq!(parse_repository("a-b/c_d.e").unwrap(), ("a-b", "c_d.e"));
        for target in [
            "acme",
            "acme/",
            "/app",
            "a/b/c",
            "../app",
            "acme/..",
            "acme/./x",
            "acme/ap p",
            "acme/app?x=1",
            "acme/app#1",
            "",
        ] {
            assert!(parse_repository(target).is_err(), "{target}");
        }
    }

    #[test]
    fn external_ids_need_a_repository_and_a_positive_number() {
        assert_eq!(
            parse_external_id("acme/app#42").unwrap(),
            ("acme", "app", 42)
        );
        for external_id in [
            "acme/app",
            "acme/app#",
            "acme/app#0",
            "acme/app#-1",
            "acme/app#x",
            "#1",
            "acme#1",
            "../x#1",
        ] {
            assert!(parse_external_id(external_id).is_err(), "{external_id}");
        }
    }
}
