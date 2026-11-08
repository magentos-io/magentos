//! Typed calls to the Magentos API and the error every tool reports.
//!
//! The CLI's client prints raw JSON and serves the operator; this one decodes
//! responses and errors for an agent. They share only how the bearer header is
//! built, so no common client crate is extracted (plan step B2).

use std::time::Duration;

use magentos_contracts::{
    ChangeId, ChangeResponse, ClaimTaskRequest, ClaimTaskResponse, ListChangesResponse,
    ListTasksResponse, ProposeChangeRequest, ReleaseTaskRequest, RenewTaskRequest, RepositoryId,
    TaskDetailResponse, TaskId, TaskResponse,
};
use reqwest::{
    RequestBuilder, StatusCode,
    header::{AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use url::Url;

use crate::config::Config;

/// How long one API call may take before it counts as uncertain.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Code for a call whose outcome is unknown because the API was not reached or
/// did not answer in time. Retrying with the same idempotency key is safe.
pub const API_UNREACHABLE: &str = "API_UNREACHABLE";
/// Code for tool arguments that do not match the tool's schema; the API uses
/// the same code for requests that fail validation.
pub const VALIDATION_FAILED: &str = "VALIDATION_FAILED";
/// Code for an API answer this adapter cannot decode.
pub const INTERNAL_ERROR: &str = "INTERNAL_ERROR";

/// A failed tool call, returned as the tool's structured error.
///
/// `code` is the API's error code exactly when the API answered; the adapter
/// adds only [`API_UNREACHABLE`], [`VALIDATION_FAILED`] for arguments it
/// refuses before calling the API, and [`INTERNAL_ERROR`].
#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
pub struct ToolError {
    /// Stable machine-readable code, such as `STALE_LEASE` or `NOT_FOUND`.
    pub code: String,
    /// Human-readable explanation.
    pub message: String,
    /// Whether the same call may succeed if retried later.
    pub retryable: bool,
    /// HTTP status of the API answer; absent when the API did not answer.
    pub http_status: Option<u16>,
    /// Seconds the API asked the caller to wait before retrying, if it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
    /// Key of the failed mutation. Retry with it when the outcome is uncertain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl ToolError {
    /// Arguments the adapter refuses before calling the API.
    pub fn validation(message: impl Into<String>) -> Self {
        Self {
            code: VALIDATION_FAILED.to_owned(),
            message: message.into(),
            retryable: false,
            http_status: None,
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    fn unreachable(error: &reqwest::Error) -> Self {
        let cause = if error.is_timeout() {
            "did not answer in time"
        } else {
            "could not be reached"
        };
        Self {
            code: API_UNREACHABLE.to_owned(),
            message: format!("the Magentos API {cause}; the outcome is unknown"),
            retryable: true,
            http_status: None,
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    fn undecodable(status: StatusCode, what: &str) -> Self {
        Self {
            code: INTERNAL_ERROR.to_owned(),
            message: format!("the Magentos API answered {status} with {what}"),
            retryable: status.is_server_error(),
            http_status: Some(status.as_u16()),
            retry_after_seconds: None,
            idempotency_key: None,
        }
    }

    /// Attaches the key of the mutation that failed.
    #[must_use]
    pub fn with_key(mut self, key: &str) -> Self {
        self.idempotency_key = Some(key.to_owned());
        self
    }
}

/// The API's error envelope.
#[derive(Deserialize)]
struct ApiErrorBody {
    code: String,
    message: String,
    retryable: bool,
}

/// Filters for [`ApiClient::list_tasks`], mirroring `GET /v1/tasks`.
#[derive(Default, Serialize)]
pub struct TaskFilter {
    /// Restrict to one repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<RepositoryId>,
    /// Restrict to one lifecycle state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Restrict to tasks carrying a `key` or `key=value` tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Maximum number of tasks to return.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Client for the agent routes of the Magentos v1 API.
#[derive(Clone)]
pub struct ApiClient {
    base: Url,
    http: reqwest::Client,
}

impl ApiClient {
    /// Builds a client that sends the configured agent token on every request.
    pub fn new(config: &Config) -> Result<Self, reqwest::Error> {
        let mut headers = HeaderMap::new();
        // `Config` trims the token and checks its prefix; a token that still
        // cannot be a header value is refused by the API as unauthenticated.
        if let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {}", config.token)) {
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .user_agent(concat!("magentos-mcp/", env!("CARGO_PKG_VERSION")))
            .timeout(REQUEST_TIMEOUT)
            .build()?;
        Ok(Self {
            base: config.api_url.clone(),
            http,
        })
    }

    fn url(&self, path: &str) -> Url {
        self.base
            .join(&format!("v1/{path}"))
            .expect("relative API paths always join")
    }

    /// `GET /v1/tasks`.
    pub async fn list_tasks(&self, filter: &TaskFilter) -> Result<ListTasksResponse, ToolError> {
        send(self.http.get(self.url("tasks")).query(filter)).await
    }

    /// `GET /v1/tasks/{task_id}`.
    pub async fn get_task(&self, task_id: TaskId) -> Result<TaskDetailResponse, ToolError> {
        send(self.http.get(self.url(&format!("tasks/{}", task_id.0)))).await
    }

    /// `POST /v1/tasks/{task_id}/claim`.
    pub async fn claim_task(
        &self,
        task_id: TaskId,
        request: &ClaimTaskRequest,
        key: &str,
    ) -> Result<ClaimTaskResponse, ToolError> {
        self.mutate(&format!("tasks/{}/claim", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/renew`.
    pub async fn renew_task(
        &self,
        task_id: TaskId,
        request: &RenewTaskRequest,
        key: &str,
    ) -> Result<ClaimTaskResponse, ToolError> {
        self.mutate(&format!("tasks/{}/renew", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/release`.
    pub async fn release_task(
        &self,
        task_id: TaskId,
        request: &ReleaseTaskRequest,
        key: &str,
    ) -> Result<TaskResponse, ToolError> {
        self.mutate(&format!("tasks/{}/release", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/changes`.
    pub async fn propose_change(
        &self,
        task_id: TaskId,
        request: &ProposeChangeRequest,
        key: &str,
    ) -> Result<ChangeResponse, ToolError> {
        self.mutate(&format!("tasks/{}/changes", task_id.0), request, key)
            .await
    }

    /// `GET /v1/changes/{change_id}`.
    pub async fn get_change(&self, change_id: ChangeId) -> Result<ChangeResponse, ToolError> {
        send(self.http.get(self.url(&format!("changes/{}", change_id.0)))).await
    }

    /// `GET /v1/changes?task_id=`.
    pub async fn list_changes(&self, task_id: TaskId) -> Result<ListChangesResponse, ToolError> {
        send(
            self.http
                .get(self.url("changes"))
                .query(&[("task_id", task_id.0)]),
        )
        .await
    }

    async fn mutate<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        key: &str,
    ) -> Result<T, ToolError> {
        send(
            self.http
                .post(self.url(path))
                .header("Idempotency-Key", key)
                .json(body),
        )
        .await
        .map_err(|error| error.with_key(key))
    }
}

/// Sends a request and decodes the success body or the API's error envelope.
async fn send<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, ToolError> {
    let response = request
        .send()
        .await
        .map_err(|error| ToolError::unreachable(&error))?;
    let status = response.status();
    let retry_after_seconds = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse().ok());
    let body = response
        .bytes()
        .await
        .map_err(|error| ToolError::unreachable(&error))?;

    if status.is_success() {
        return serde_json::from_slice(&body).map_err(|_| {
            ToolError::undecodable(status, "a body this adapter does not understand")
        });
    }
    let envelope: ApiErrorBody = serde_json::from_slice(&body)
        .map_err(|_| ToolError::undecodable(status, "no error envelope"))?;
    Err(ToolError {
        code: envelope.code,
        message: envelope.message,
        retryable: envelope.retryable,
        http_status: Some(status.as_u16()),
        retry_after_seconds,
        idempotency_key: None,
    })
}
