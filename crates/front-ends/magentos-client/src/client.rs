//! Connection settings, typed calls, and raw access to the API.

use std::{sync::Arc, time::Duration};

use magentos_contracts::{
    AGENT_SIGNALS_EVENT, ANALYTICS_LIVE_EVENT, ATTEMPT_ACTIVITY_EVENT, ATTEMPT_OUTPUT_EVENT,
    AccountResponse, AgentCommandRequest, AgentDrain, AgentDrainList, AgentId, AgentResponse,
    AgentTokenId, AgentTokenResponse, AlertList, AlertRule, AlertRuleSpec, AnalyticsName,
    AnswerDecisionRequest, AnswerProposalRequest, AttemptControl, AttemptMessage,
    AttemptMessageList, AttemptOutputPage, AttemptOutputQuery, CHANGE_LOG_COMMITTED_EVENT,
    ChangeDiffResponse, ChangeId, ChangeIntegrationResponse, ChangeLogPage, ChangeLogQuery,
    ChangeLogStreamQuery, ChangeResponse, ChangeVerificationResponse, ClaimTaskRequest,
    ClaimTaskResponse, CodeFileResponse, CodeQuery, CodeTreeResponse,
    CompleteOAuthConnectionRequest, ConnectionId, ConnectionResponse, ControlRequest,
    CreateAccountRequest, CreateAgentRequest, CreateGroupRequest, CreateOrganizationRequest,
    CreateProjectRequest, CreateRepositoryRequest, CreateRoleBindingRequest, CreateRoleRequest,
    CreateTaskRequest, CreateTrackerIssueRequest, DeadLetterResponse, DefineMetricRequest,
    DefinedMetric, DeleteResourceResponse, DeleteSecretResponse, DeviceAuthorizationPollResponse,
    DeviceAuthorizationResponse, DocumentKey, DocumentKind, DocumentResponse, EnvironmentName,
    Estimate, EstimateName, EstimateQuery, FlowRunResponse, Freshness, GroupId,
    GroupMemberResponse, GroupResponse, InterventionReportQuery, InterventionReportResponse,
    IssueAgentTokenRequest, ListAccountsResponse, ListAgentTokensResponse, ListAgentsResponse,
    ListBlueprintsResponse, ListChangesQuery, ListChangesResponse, ListConnectionsResponse,
    ListDeadLettersResponse, ListDependenciesQuery, ListDependenciesResponse, ListGroupsResponse,
    ListOrganizationsResponse, ListProjectsResponse, ListRepositoriesResponse,
    ListRevisionsResponse, ListRoleBindingsQuery, ListRoleBindingsResponse, ListRolesResponse,
    ListSecretsResponse, ListTagsResponse, ListTasksResponse, ListTrackerIssuesQuery,
    ListUsersResponse, MaterializeFeatureRequest, MaterializeFeatureResponse, MeResponse,
    MetricCatalog, MetricQuery, MetricResult, MoveGroupRequest, MoveProjectRequest, MoveReport,
    MoveRepositoryRequest, NextTaskRequest, NextTaskResponse, OrganizationResponse, PlacementPlan,
    PlacementPolicy, PlacementPolicyResponse, PollDeviceAuthorizationRequest, Price,
    PriceDefinition, PriceList, ProjectId, ProjectOwner, ProjectResponse, ProposalResponse,
    ProposeChangeRequest, ProposeDocumentRequest, ProposeTicketRequest, RegisterRunnerHostRequest,
    ReleaseTaskRequest, RenameRequest, RenewTaskRequest, ReportAttemptRequest,
    ReportAttemptResponse, ReportAvailabilityRequest, ReportEventsRequest, ReportEventsResponse,
    RepositoryHeadResponse, RepositoryId, RepositoryResponse, RequeueTaskRequest, ResourceKind,
    ResourceTreeResponse, ReviewChangeRequest, RevisionDiffResponse, RevisionResponse,
    RoleBindingId, RoleBindingResponse, RoleId, RoleResponse, RollbackDocumentRequest,
    RunnerHostAvailability, RunnerHostId, RunnerHostList, RunnerHostResponse, SaveDocumentRequest,
    ScopeRef, SecretName, SecretResponse, SecretScope, SendMessageRequest,
    SetDocumentStatusRequest, SetSecretRequest, SetTagRequest, SimulatePlacementRequest,
    StartDeviceAuthorizationRequest, StartFlowRequest, StartOAuthConnectionRequest,
    StartOAuthConnectionResponse, SubmitVerificationRequest, TagResponse, TaskDependencyResponse,
    TaskDetailResponse, TaskId, TaskResponse, TaskSecretsResponse, TicketProposal,
    TrackerContainer, TrackerIssue, TrackerPage, TrackerPageRequest, UpdateAccountRequest,
    UpdateAgentRequest, UpdateProjectRequest, UpdateRepositoryRequest, UpdateRoleRequest,
    UpdateTaskRequest, UserId,
};
use reqwest::{
    RequestBuilder,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use thiserror::Error;
use url::Url;
use uuid::Uuid;

use crate::{error::ApiError, session::Session, stream::ChangeLogStream};

/// Path prefix of the API version the typed calls speak.
const API_VERSION: &str = "v1";
/// Correlation label the API records with every change a request makes.
const REQUEST_ID_HEADER: &str = "x-request-id";
/// Longest request ID the API records; it ignores longer ones.
const MAX_REQUEST_ID_LENGTH: usize = 128;
/// The identity service's answer for an agent it has not learned of yet.
const AGENT_UNKNOWN: &str = "AGENT_UNKNOWN";
/// How long [`ApiClient::issue_agent_token`] waits for the identity service
/// to learn of a new agent.
pub const AGENT_KNOWN_WITHIN: Duration = Duration::from_secs(20);

/// Why a client cannot be built. Messages never include the token.
#[derive(Debug, Error)]
pub enum ClientError {
    /// The base URL is not an http or https URL.
    #[error("the Magentos API URL must be an http or https URL")]
    InvalidBaseUrl,
    /// The token holds characters an HTTP header cannot carry.
    #[error("the token contains characters that cannot be sent in a header")]
    InvalidToken,
    /// The HTTP client could not be set up.
    #[error(transparent)]
    Http(#[from] reqwest::Error),
}

/// Settings of an [`ApiClient`], from [`ApiClient::builder`].
pub struct ClientBuilder {
    base_url: Url,
    token: Option<String>,
    session: Option<Arc<Session>>,
    user_agent: String,
    timeout: Option<Duration>,
}

impl ClientBuilder {
    /// Sends `token` as the bearer token: the operator token or an agent
    /// token (`mag_...`).
    ///
    /// It is trimmed, because shells and config files add line breaks to
    /// piped and pasted values; a blank token sends none.
    #[must_use]
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Sends the access tokens of a signed-in person's `session` with the
    /// typed calls and the change log stream, refreshing them as they expire.
    /// [`ApiClient::http`] sends only [`ClientBuilder::token`], so give it an
    /// access token of the session too when raw requests are made.
    #[must_use]
    pub fn session(mut self, session: Arc<Session>) -> Self {
        self.session = Some(session);
        self
    }

    /// Names the calling program in `User-Agent`, such as `magentos-cli/1.7.0`.
    #[must_use]
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = user_agent.into();
        self
    }

    /// Bounds each typed call; past it the call fails with
    /// [`API_UNREACHABLE`](crate::API_UNREACHABLE). The change log stream and
    /// requests sent through [`ApiClient::http`] are not bounded by it.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn build(self) -> Result<ApiClient, ClientError> {
        let mut base_url = self.base_url;
        if !matches!(base_url.scheme(), "http" | "https") || base_url.cannot_be_a_base() {
            return Err(ClientError::InvalidBaseUrl);
        }
        // Without a trailing `/`, joining a path would replace the last segment.
        if !base_url.path().ends_with('/') {
            let path = format!("{}/", base_url.path());
            base_url.set_path(&path);
        }

        let mut headers = HeaderMap::new();
        let token = self
            .token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty());
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| ClientError::InvalidToken)?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }

        let http = reqwest::Client::builder()
            .default_headers(headers)
            .user_agent(self.user_agent)
            .build()?;
        Ok(ApiClient {
            base_url,
            http,
            timeout: self.timeout,
            bearer: None,
            session: self.session,
        })
    }
}

/// Filters for [`ApiClient::list_tasks`], mirroring `GET /v1/tasks`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TaskFilter {
    /// Restrict to the repositories of one project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Restrict to one repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<RepositoryId>,
    /// Restrict to one lifecycle state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Restrict to tasks carrying a `key` or `key=value` tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Continue after the previous page: its `next_after`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Maximum number of tasks to return.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Client for one Magentos API. Cloning it is cheap and shares connections.
#[derive(Clone)]
pub struct ApiClient {
    base_url: Url,
    http: reqwest::Client,
    timeout: Option<Duration>,
    /// Token of [`ApiClient::with_token`], sent in place of the default one.
    bearer: Option<HeaderValue>,
    /// The signed-in person whose access tokens the typed calls send.
    session: Option<Arc<Session>>,
}

impl ApiClient {
    /// Starts the settings of a client for the API at `base_url`.
    pub fn builder(base_url: Url) -> ClientBuilder {
        ClientBuilder {
            base_url,
            token: None,
            session: None,
            user_agent: concat!("magentos-client/", env!("CARGO_PKG_VERSION")).to_owned(),
            timeout: None,
        }
    }

    /// A client for the same API that sends `token` instead of this client's own.
    ///
    /// It shares this client's connections, so a server acting for many callers
    /// builds one client and derives one of these per request instead of
    /// opening new connections. Only the typed calls send `token`:
    /// [`ApiClient::http`] and the change log stream do not, and are refused by
    /// the API for lack of a token.
    pub fn with_token(&self, token: &str) -> Result<Self, ClientError> {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", token.trim()))
            .map_err(|_| ClientError::InvalidToken)?;
        value.set_sensitive(true);
        Ok(Self {
            bearer: Some(value),
            session: None,
            ..self.clone()
        })
    }

    /// The API base URL, ending in `/`.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// The Git proxy's remote for a repository, `<base>/git/<id>.git`: Git
    /// clones, fetches, and pushes there with an agent token.
    pub fn git_remote_url(&self, repository_id: RepositoryId) -> Url {
        git_remote_url(&self.base_url, repository_id)
    }

    /// Resolves a path under the base URL, such as `healthz` or `v1/tasks`.
    pub fn endpoint(&self, path: &str) -> Result<Url, url::ParseError> {
        self.base_url.join(path)
    }

    /// The HTTP client, which sends the token and user label on every
    /// request, for routes without a typed call.
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Resolves a path of the API version the typed calls speak.
    pub(crate) fn route(&self, path: &str) -> Url {
        self.endpoint(&format!("{API_VERSION}/{path}"))
            .expect("relative API paths always join")
    }

    /// Resolves a path of the identity service, which the API forwards.
    pub(crate) fn identity_route(&self, path: &str) -> Url {
        self.endpoint(&format!("identity/{API_VERSION}/{path}"))
            .expect("relative identity paths always join")
    }

    /// Resolves a path of the analytics service, which the API forwards.
    pub(crate) fn analytics_route(&self, path: &str) -> Url {
        self.endpoint(&format!("analytics/{API_VERSION}/{path}"))
            .expect("relative analytics paths always join")
    }

    /// `GET /analytics/v1/metrics`: every metric a query may name, at the
    /// analytics service through the API.
    pub async fn analytics_metrics(&self) -> Result<MetricCatalog, ApiError> {
        self.send(self.http.get(self.analytics_route("metrics")))
            .await
    }

    /// `POST /analytics/v1/query`: metrics by dimensions over time, limited
    /// to the projects the token may read. It changes nothing, so it takes
    /// no idempotency key.
    pub async fn analytics_query(&self, query: &MetricQuery) -> Result<MetricResult, ApiError> {
        self.send(self.http.post(self.analytics_route("query")).json(query))
            .await
    }

    /// `POST /analytics/v1/events`: what an agent's runner reports about its
    /// attempts. Each report's id makes sending it again harmless, so it
    /// takes no idempotency key.
    pub async fn analytics_report(
        &self,
        request: &ReportEventsRequest,
    ) -> Result<ReportEventsResponse, ApiError> {
        self.send(self.http.post(self.analytics_route("events")).json(request))
            .await
    }

    /// `GET /analytics/v1/live`: follows what is going on now within the
    /// caller's projects, through the API. Each [`Commit`](crate::Commit)
    /// holds a `LiveSnapshot`: one when the stream opens, then one whenever
    /// it changes.
    pub fn analytics_live_stream(&self) -> ChangeLogStream<AttemptOutputQuery> {
        ChangeLogStream::new(
            self.clone(),
            self.analytics_route("live"),
            AttemptOutputQuery::default(),
            ANALYTICS_LIVE_EVENT,
        )
    }

    /// `GET /analytics/v1/alerts`: the alert rules the caller may see, and
    /// where each stands.
    pub async fn analytics_alerts(&self) -> Result<AlertList, ApiError> {
        self.send(self.http.get(self.analytics_route("alerts")))
            .await
    }

    /// `POST /analytics/v1/alerts`: defines an alert rule, or its next
    /// version (administrators and the operator). The same rule again
    /// answers the current version, so it takes no idempotency key.
    pub async fn analytics_define_alert(
        &self,
        rule: &AlertRuleSpec,
    ) -> Result<AlertRule, ApiError> {
        self.send(self.http.post(self.analytics_route("alerts")).json(rule))
            .await
    }

    /// `DELETE /analytics/v1/alerts/{name}`: removes an alert rule and
    /// answers it as it was (administrators and the operator).
    pub async fn analytics_remove_alert(
        &self,
        name: &AnalyticsName,
    ) -> Result<AlertRule, ApiError> {
        self.send(
            self.http
                .delete(self.analytics_route(&format!("alerts/{name}"))),
        )
        .await
    }

    /// `POST /analytics/v1/metrics`: defines a metric, or its next version
    /// (administrators and the operator). The same definition again answers
    /// the current version, so it takes no idempotency key.
    pub async fn analytics_define_metric(
        &self,
        request: &DefineMetricRequest,
    ) -> Result<DefinedMetric, ApiError> {
        self.send(
            self.http
                .post(self.analytics_route("metrics"))
                .json(request),
        )
        .await
    }

    /// `GET /analytics/v1/estimates/{name}`: a distribution to sample from,
    /// from the narrowest scope of `query` with enough facts.
    pub async fn analytics_estimate(
        &self,
        name: EstimateName,
        query: &EstimateQuery,
    ) -> Result<Estimate, ApiError> {
        let name = serde_json::to_value(name)
            .ok()
            .and_then(|name| name.as_str().map(str::to_owned))
            .unwrap_or_default();
        self.send(
            self.http
                .get(self.analytics_route(&format!("estimates/{name}")))
                .query(query),
        )
        .await
    }

    /// `GET /analytics/v1/prices`: what model tokens cost, by model and moment.
    pub async fn analytics_prices(&self) -> Result<PriceList, ApiError> {
        self.send(self.http.get(self.analytics_route("prices")))
            .await
    }

    /// `POST /analytics/v1/prices`: a price from a moment on (administrators
    /// and the operator). The model and moment identify it, so defining it
    /// again is harmless and it takes no idempotency key.
    pub async fn analytics_define_price(&self, price: &PriceDefinition) -> Result<Price, ApiError> {
        self.send(self.http.post(self.analytics_route("prices")).json(price))
            .await
    }

    /// `GET /analytics/v1/freshness`: how current the analytics are.
    pub async fn analytics_freshness(&self) -> Result<Freshness, ApiError> {
        self.send(self.http.get(self.analytics_route("freshness")))
            .await
    }

    /// `GET /v1/me`: who the token belongs to and what it may do.
    pub async fn me(&self) -> Result<MeResponse, ApiError> {
        self.send(self.http.get(self.route("me"))).await
    }

    /// `GET /v1/tasks`.
    pub async fn list_tasks(&self, filter: &TaskFilter) -> Result<ListTasksResponse, ApiError> {
        self.send(self.http.get(self.route("tasks")).query(filter))
            .await
    }

    /// `GET /v1/tasks/{task_id}`.
    pub async fn get_task(&self, task_id: TaskId) -> Result<TaskDetailResponse, ApiError> {
        self.send(self.http.get(self.route(&format!("tasks/{}", task_id.0))))
            .await
    }

    /// `POST /v1/tasks/next`: claims the next eligible task of the agent's
    /// project, or answers `claimed: null` when none is.
    pub async fn next_task(
        &self,
        request: &NextTaskRequest,
        key: &str,
    ) -> Result<NextTaskResponse, ApiError> {
        self.mutate("tasks/next", request, key).await
    }

    /// `POST /v1/tasks/{task_id}/claim`.
    pub async fn claim_task(
        &self,
        task_id: TaskId,
        request: &ClaimTaskRequest,
        key: &str,
    ) -> Result<ClaimTaskResponse, ApiError> {
        self.mutate(&format!("tasks/{}/claim", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/renew`.
    pub async fn renew_task(
        &self,
        task_id: TaskId,
        request: &RenewTaskRequest,
        key: &str,
    ) -> Result<ClaimTaskResponse, ApiError> {
        self.mutate(&format!("tasks/{}/renew", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/release`.
    pub async fn release_task(
        &self,
        task_id: TaskId,
        request: &ReleaseTaskRequest,
        key: &str,
    ) -> Result<TaskResponse, ApiError> {
        self.mutate(&format!("tasks/{}/release", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/reports`: what the attempt is doing. It
    /// takes no idempotency key: the API stores each line number once.
    pub async fn report_attempt(
        &self,
        task_id: TaskId,
        request: &ReportAttemptRequest,
    ) -> Result<ReportAttemptResponse, ApiError> {
        let url = self.route(&format!("tasks/{}/reports", task_id.0));
        self.send(self.http.post(url).json(request)).await
    }

    /// `POST /v1/tasks/{task_id}/changes`.
    pub async fn propose_change(
        &self,
        task_id: TaskId,
        request: &ProposeChangeRequest,
        key: &str,
    ) -> Result<ChangeResponse, ApiError> {
        self.mutate(&format!("tasks/{}/changes", task_id.0), request, key)
            .await
    }

    /// `GET /v1/changes/{change_id}/verification`.
    pub async fn get_change_verification(
        &self,
        change_id: ChangeId,
    ) -> Result<ChangeVerificationResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("changes/{}/verification", change_id.0))),
        )
        .await
    }

    /// `POST /v1/tasks/{task_id}/verification`: a test's checks or a review.
    pub async fn submit_verification(
        &self,
        task_id: TaskId,
        request: &SubmitVerificationRequest,
        key: &str,
    ) -> Result<ChangeIntegrationResponse, ApiError> {
        self.mutate(&format!("tasks/{}/verification", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/proposals`: the ticket a discussion's agent
    /// proposes.
    pub async fn propose_ticket(
        &self,
        task_id: TaskId,
        request: &ProposeTicketRequest,
        key: &str,
    ) -> Result<TicketProposal, ApiError> {
        self.mutate(&format!("tasks/{}/proposals", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/split`: splits a task into subtasks within
    /// the limits. An agent names the plan task whose lease it holds.
    pub async fn split_task(
        &self,
        task_id: TaskId,
        request: &magentos_contracts::SplitTaskRequest,
        key: &str,
    ) -> Result<magentos_contracts::SplitTaskResponse, ApiError> {
        self.mutate(&format!("tasks/{}/split", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/needs-split`: the holder of a task's lease
    /// says it is too big; a plan task is made when the limits allow it.
    pub async fn needs_split(
        &self,
        task_id: TaskId,
        request: &magentos_contracts::NeedsSplitRequest,
        key: &str,
    ) -> Result<magentos_contracts::NeedsSplitResponse, ApiError> {
        self.mutate(&format!("tasks/{}/needs-split", task_id.0), request, key)
            .await
    }

    /// `GET /v1/tasks/{task_id}/split-proposals`: the splits agents proposed.
    pub async fn list_split_proposals(
        &self,
        task_id: TaskId,
    ) -> Result<magentos_contracts::ListSplitProposalsResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("tasks/{}/split-proposals", task_id.0))),
        )
        .await
    }

    /// `POST /v1/tasks/{task_id}/split-proposals/{id}/answer`: a person accepts
    /// a proposed split, which makes its subtasks, or rejects it.
    pub async fn answer_split_proposal(
        &self,
        task_id: TaskId,
        proposal_id: Uuid,
        accept: bool,
        key: &str,
    ) -> Result<magentos_contracts::SplitProposalResponse, ApiError> {
        self.mutate(
            &format!("tasks/{}/split-proposals/{proposal_id}/answer", task_id.0),
            &magentos_contracts::AnswerSplitProposalRequest { accept },
            key,
        )
        .await
    }

    /// `GET /v1/limits?repository_id=`: the limits in force at a repository.
    pub async fn effective_limits(
        &self,
        repository_id: magentos_contracts::RepositoryId,
    ) -> Result<magentos_contracts::EffectiveLimitsResponse, ApiError> {
        self.send(
            self.http
                .get(self.route("limits"))
                .query(&[("repository_id", repository_id.0)]),
        )
        .await
    }

    /// `GET /v1/documents/{kind}`: the documents of a kind that `scope` holds.
    pub async fn list_documents(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
    ) -> Result<Vec<DocumentResponse>, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("documents/{}", kind.as_str())))
                .query(&scope_query(scope)),
        )
        .await
    }

    /// `GET /v1/documents/{kind}/{name}`: a document's head at `scope`.
    pub async fn get_document(&self, key: &DocumentKey) -> Result<DocumentResponse, ApiError> {
        self.get_scoped(&document_path(key, ""), key.scope, &[])
            .await
    }

    /// `GET /v1/documents/{kind}/{name}/layers`: the layers that apply at
    /// `scope`, widest first.
    pub async fn document_layers(
        &self,
        key: &DocumentKey,
    ) -> Result<Vec<DocumentResponse>, ApiError> {
        self.get_scoped(&document_path(key, "/layers"), key.scope, &[])
            .await
    }

    /// `GET /v1/documents/{kind}/{name}/revisions`: its history, newest first.
    pub async fn document_revisions(
        &self,
        key: &DocumentKey,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<ListRevisionsResponse, ApiError> {
        let mut extra = Vec::new();
        if let Some(before) = before {
            extra.push(("before", before.to_string()));
        }
        if let Some(limit) = limit {
            extra.push(("limit", limit.to_string()));
        }
        self.get_scoped(&document_path(key, "/revisions"), key.scope, &extra)
            .await
    }

    /// `GET /v1/documents/{kind}/{name}/revisions/{revision}`.
    pub async fn document_revision(
        &self,
        key: &DocumentKey,
        revision: i64,
    ) -> Result<RevisionResponse, ApiError> {
        self.get_scoped(
            &document_path(key, &format!("/revisions/{revision}")),
            key.scope,
            &[],
        )
        .await
    }

    /// `GET /v1/documents/{kind}/{name}/diff?from=&to=`.
    pub async fn document_diff(
        &self,
        key: &DocumentKey,
        from: i64,
        to: i64,
    ) -> Result<RevisionDiffResponse, ApiError> {
        self.get_scoped(
            &document_path(key, "/diff"),
            key.scope,
            &[("from", from.to_string()), ("to", to.to_string())],
        )
        .await
    }

    /// `PUT /v1/documents/{kind}/{name}`: saves a revision.
    pub async fn save_document(
        &self,
        kind: DocumentKind,
        name: &str,
        request: &SaveDocumentRequest,
        key: &str,
    ) -> Result<DocumentResponse, ApiError> {
        let url = self.route(&format!("documents/{}/{name}", kind.as_str()));
        self.keyed(self.http.put(url).json(request), key).await
    }

    /// `POST /v1/documents/{kind}/{name}/rollback`: a new revision that copies
    /// an old one.
    pub async fn rollback_document(
        &self,
        kind: DocumentKind,
        name: &str,
        request: &RollbackDocumentRequest,
        key: &str,
    ) -> Result<DocumentResponse, ApiError> {
        self.mutate(
            &format!("documents/{}/{name}/rollback", kind.as_str()),
            request,
            key,
        )
        .await
    }

    /// `POST /v1/documents/{kind}/{name}/status`: approves a revision or
    /// sends it back to draft.
    pub async fn set_document_status(
        &self,
        kind: DocumentKind,
        name: &str,
        request: &SetDocumentStatusRequest,
        key: &str,
    ) -> Result<DocumentResponse, ApiError> {
        self.mutate(
            &format!("documents/{}/{name}/status", kind.as_str()),
            request,
            key,
        )
        .await
    }

    /// `POST /v1/documents/{kind}/{name}/proposals`: proposes a revision.
    pub async fn propose_document(
        &self,
        kind: DocumentKind,
        name: &str,
        request: &ProposeDocumentRequest,
        key: &str,
    ) -> Result<ProposalResponse, ApiError> {
        self.mutate(
            &format!("documents/{}/{name}/proposals", kind.as_str()),
            request,
            key,
        )
        .await
    }

    /// `GET /v1/documents/{kind}/proposals`: the open proposals at `scope`.
    pub async fn list_document_proposals(
        &self,
        kind: DocumentKind,
        scope: ScopeRef,
    ) -> Result<Vec<ProposalResponse>, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("documents/{}/proposals", kind.as_str())))
                .query(&scope_query(scope)),
        )
        .await
    }

    /// `POST /v1/documents/proposals/{id}/answer`: accepts or rejects one.
    pub async fn answer_document_proposal(
        &self,
        proposal_id: Uuid,
        request: &AnswerProposalRequest,
        key: &str,
    ) -> Result<ProposalResponse, ApiError> {
        self.mutate(
            &format!("documents/proposals/{proposal_id}/answer"),
            request,
            key,
        )
        .await
    }

    /// `GET /v1/me/preferences`: the caller's preferences.
    pub async fn get_preferences(&self) -> Result<DocumentResponse, ApiError> {
        self.send(self.http.get(self.route("me/preferences"))).await
    }

    /// `PUT /v1/me/preferences`: saves the caller's preferences.
    pub async fn put_preferences(
        &self,
        request: &magentos_contracts::SavePreferencesRequest,
        key: &str,
    ) -> Result<DocumentResponse, ApiError> {
        self.keyed(
            self.http.put(self.route("me/preferences")).json(request),
            key,
        )
        .await
    }

    /// `GET /v1/blueprints`: the documents a deployment starts from.
    pub async fn list_blueprints(&self) -> Result<ListBlueprintsResponse, ApiError> {
        self.send(self.http.get(self.route("blueprints"))).await
    }

    /// `GET /v1/tasks/{task_id}/flow`: the flow run of a task.
    pub async fn get_flow_run(&self, task_id: TaskId) -> Result<FlowRunResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("tasks/{}/flow", task_id.0))),
        )
        .await
    }

    /// `POST /v1/tasks/{task_id}/flow`: starts a flow on a task.
    pub async fn start_flow(
        &self,
        task_id: TaskId,
        request: &StartFlowRequest,
        key: &str,
    ) -> Result<FlowRunResponse, ApiError> {
        self.mutate(&format!("tasks/{}/flow", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/flow/approve`: approves the step the run
    /// waits for.
    pub async fn approve_flow_step(
        &self,
        task_id: TaskId,
        key: &str,
    ) -> Result<FlowRunResponse, ApiError> {
        self.mutate(
            &format!("tasks/{}/flow/approve", task_id.0),
            &serde_json::json!({}),
            key,
        )
        .await
    }

    /// `POST /v1/features/materialize`: turns an approved brief into tasks.
    pub async fn materialize_feature(
        &self,
        request: &MaterializeFeatureRequest,
        key: &str,
    ) -> Result<MaterializeFeatureResponse, ApiError> {
        self.mutate("features/materialize", request, key).await
    }

    /// `POST /v1/features/{name}/answer`: answers one decision of a brief.
    pub async fn answer_feature_decision(
        &self,
        name: &str,
        request: &AnswerDecisionRequest,
        key: &str,
    ) -> Result<DocumentResponse, ApiError> {
        self.mutate(&format!("features/{name}/answer"), request, key)
            .await
    }

    /// `GET /v1/changes/{change_id}`.
    pub async fn get_change(&self, change_id: ChangeId) -> Result<ChangeResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("changes/{}", change_id.0))),
        )
        .await
    }

    /// `GET /v1/changes?task_id=`.
    pub async fn list_changes(&self, task_id: TaskId) -> Result<ListChangesResponse, ApiError> {
        self.send(
            self.http
                .get(self.route("changes"))
                .query(&[("task_id", task_id.0)]),
        )
        .await
    }

    /// `POST /v1/tasks`: a task on a repository's base commit. Operator only.
    pub async fn create_task(
        &self,
        request: &CreateTaskRequest,
        key: &str,
    ) -> Result<TaskResponse, ApiError> {
        self.mutate("tasks", request, key).await
    }

    /// `GET /v1/dependencies`: which tasks wait on which, with every task
    /// named. Operator only.
    pub async fn list_dependencies(
        &self,
        query: &ListDependenciesQuery,
    ) -> Result<ListDependenciesResponse, ApiError> {
        self.send(self.http.get(self.route("dependencies")).query(query))
            .await
    }

    /// `PUT /v1/tasks/{task_id}/dependencies/{depends_on}`: the task waits
    /// on another of its project. Operator only.
    pub async fn add_dependency(
        &self,
        task_id: TaskId,
        depends_on: TaskId,
        key: &str,
    ) -> Result<TaskDependencyResponse, ApiError> {
        let path = format!("tasks/{}/dependencies/{}", task_id.0, depends_on.0);
        self.keyed(self.http.put(self.route(&path)), key).await
    }

    /// `DELETE /v1/tasks/{task_id}/dependencies/{depends_on}`: the task no
    /// longer waits on it. Operator only.
    pub async fn remove_dependency(
        &self,
        task_id: TaskId,
        depends_on: TaskId,
        key: &str,
    ) -> Result<TaskDependencyResponse, ApiError> {
        let path = format!("tasks/{}/dependencies/{}", task_id.0, depends_on.0);
        self.keyed(self.http.delete(self.route(&path)), key).await
    }

    /// `GET /v1/repositories/{repository_id}/head`: where the repository's
    /// default ref points on its Git host now. Operator only.
    pub async fn repository_head(
        &self,
        repository_id: RepositoryId,
    ) -> Result<RepositoryHeadResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("repositories/{}/head", repository_id.0))),
        )
        .await
    }

    /// `GET /v1/repositories/{repository_id}/tree`: one directory of the
    /// repository at a commit, read from its Git host. Operator only.
    pub async fn repository_tree(
        &self,
        repository_id: RepositoryId,
        query: &CodeQuery,
    ) -> Result<CodeTreeResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("repositories/{}/tree", repository_id.0)))
                .query(query),
        )
        .await
    }

    /// `GET /v1/repositories/{repository_id}/file`: one file of the repository
    /// at a commit, as text or with the reason it is not shown. Operator only.
    pub async fn repository_file(
        &self,
        repository_id: RepositoryId,
        query: &CodeQuery,
    ) -> Result<CodeFileResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("repositories/{}/file", repository_id.0)))
                .query(query),
        )
        .await
    }

    /// `GET /v1/connections/{connection_id}/discover`: one page of the
    /// repositories the connection can reach. Operator only.
    pub async fn discover(
        &self,
        connection_id: ConnectionId,
        page: &TrackerPageRequest,
    ) -> Result<TrackerPage<TrackerContainer>, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("connections/{}/discover", connection_id.0)))
                .query(page),
        )
        .await
    }

    /// `POST /v1/connections/oauth/authorize`: begins a browser authorization
    /// and returns the provider URL to open. Operator only. It takes no
    /// idempotency key: the authorization it starts is single use.
    pub async fn start_oauth(
        &self,
        request: &StartOAuthConnectionRequest,
    ) -> Result<StartOAuthConnectionResponse, ApiError> {
        self.send(
            self.http
                .post(self.route("connections/oauth/authorize"))
                .json(request),
        )
        .await
    }

    /// `POST /v1/connections/oauth/complete`: exchanges the code the provider
    /// redirected with and creates the connection. Operator only.
    pub async fn complete_oauth(
        &self,
        request: &CompleteOAuthConnectionRequest,
    ) -> Result<ConnectionResponse, ApiError> {
        self.send(
            self.http
                .post(self.route("connections/oauth/complete"))
                .json(request),
        )
        .await
    }

    /// `POST /v1/connections/oauth/device`: begins a device authorization for a
    /// terminal that cannot receive a redirect. Operator only.
    pub async fn start_device_authorization(
        &self,
        request: &StartDeviceAuthorizationRequest,
    ) -> Result<DeviceAuthorizationResponse, ApiError> {
        self.send(
            self.http
                .post(self.route("connections/oauth/device"))
                .json(request),
        )
        .await
    }

    /// `POST /v1/connections/oauth/device/poll`: asks whether the operator has
    /// agreed. Poll no faster than the `interval` the last answer named; an
    /// earlier poll is answered `pending` without asking the provider.
    pub async fn poll_device_authorization(
        &self,
        request: &PollDeviceAuthorizationRequest,
    ) -> Result<DeviceAuthorizationPollResponse, ApiError> {
        self.send(
            self.http
                .post(self.route("connections/oauth/device/poll"))
                .json(request),
        )
        .await
    }

    /// `GET /v1/connections/{connection_id}/issues`: one page of a tracker's
    /// issues. Operator only.
    pub async fn list_issues(
        &self,
        connection_id: ConnectionId,
        query: &ListTrackerIssuesQuery,
    ) -> Result<TrackerPage<TrackerIssue>, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("connections/{}/issues", connection_id.0)))
                .query(query),
        )
        .await
    }

    /// `POST /v1/connections/{connection_id}/issues`: opens an issue in the
    /// tracker, once per key. Administrators and the operator.
    pub async fn create_issue(
        &self,
        connection_id: ConnectionId,
        request: &CreateTrackerIssueRequest,
        key: &str,
    ) -> Result<TrackerIssue, ApiError> {
        self.mutate(
            &format!("connections/{}/issues", connection_id.0),
            request,
            key,
        )
        .await
    }

    /// `POST /v1/tasks/{task_id}/requeue`: a failed or blocked task back to
    /// the queue with more attempts. Operator only.
    pub async fn requeue_task(
        &self,
        task_id: TaskId,
        request: &RequeueTaskRequest,
        key: &str,
    ) -> Result<TaskResponse, ApiError> {
        self.mutate(&format!("tasks/{}/requeue", task_id.0), request, key)
            .await
    }

    /// `GET /v1/reports/interventions`: how often the operator stepped in
    /// for each change that landed. Operator only.
    pub async fn intervention_report(
        &self,
        query: &InterventionReportQuery,
    ) -> Result<InterventionReportResponse, ApiError> {
        self.send(
            self.http
                .get(self.route("reports/interventions"))
                .query(query),
        )
        .await
    }

    /// `GET /v1/dead-letters`: the deliveries the worker gave up on, newest
    /// first. Operator only.
    pub async fn list_dead_letters(&self) -> Result<ListDeadLettersResponse, ApiError> {
        self.send(self.http.get(self.route("dead-letters"))).await
    }

    /// `POST /v1/dead-letters/{delivery_id}/retry`: sends a dead letter back
    /// to the worker. Operator only.
    pub async fn retry_dead_letter(
        &self,
        delivery_id: Uuid,
        key: &str,
    ) -> Result<DeadLetterResponse, ApiError> {
        let request = self
            .http
            .post(self.route(&format!("dead-letters/{delivery_id}/retry")));
        self.keyed(request, key).await
    }

    /// `GET /v1/changes/{change_id}/integration`: the pull request, checks,
    /// verdicts, and policy of a change.
    pub async fn get_change_integration(
        &self,
        change_id: ChangeId,
    ) -> Result<ChangeIntegrationResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("changes/{}/integration", change_id.0))),
        )
        .await
    }

    /// `GET /v1/changes/{change_id}/diff`: what a change does to its base, as
    /// the Git host compares them.
    pub async fn get_change_diff(
        &self,
        change_id: ChangeId,
    ) -> Result<ChangeDiffResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("changes/{}/diff", change_id.0))),
        )
        .await
    }

    /// `POST /v1/changes/{change_id}/approve`. Operator only.
    pub async fn approve_change(
        &self,
        change_id: ChangeId,
        request: &ReviewChangeRequest,
        key: &str,
    ) -> Result<ChangeIntegrationResponse, ApiError> {
        self.mutate(&format!("changes/{}/approve", change_id.0), request, key)
            .await
    }

    /// `POST /v1/changes/{change_id}/reject`. Operator only.
    pub async fn reject_change(
        &self,
        change_id: ChangeId,
        request: &ReviewChangeRequest,
        key: &str,
    ) -> Result<ChangeIntegrationResponse, ApiError> {
        self.mutate(&format!("changes/{}/reject", change_id.0), request, key)
            .await
    }

    /// `PATCH /v1/repositories/{repository_id}`: its name, remote, default
    /// ref, or integration policy. Operator only.
    pub async fn update_repository(
        &self,
        repository_id: RepositoryId,
        request: &UpdateRepositoryRequest,
        key: &str,
    ) -> Result<RepositoryResponse, ApiError> {
        let request = self
            .http
            .patch(self.route(&format!("repositories/{}", repository_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `GET /v1/logs/stream`: follows the change log from the point `query`
    /// names. Nothing is sent until the first [`ChangeLogStream::next`].
    pub fn change_log_stream(&self, query: ChangeLogStreamQuery) -> ChangeLogStream {
        ChangeLogStream::new(
            self.clone(),
            self.route("logs/stream"),
            query,
            CHANGE_LOG_COMMITTED_EVENT,
        )
    }

    /// `GET /v1/tasks/{task_id}/output/stream`: follows an attempt's output.
    /// Each [`Commit`](crate::Commit) holds an `AttemptOutputPage`.
    pub fn attempt_output_stream(
        &self,
        task_id: TaskId,
        query: AttemptOutputQuery,
    ) -> ChangeLogStream<AttemptOutputQuery> {
        ChangeLogStream::new(
            self.clone(),
            self.route(&format!("tasks/{}/output/stream", task_id.0)),
            query,
            ATTEMPT_OUTPUT_EVENT,
        )
    }

    /// `GET /v1/attempts/stream`: follows what live attempts are doing. Each
    /// [`Commit`](crate::Commit) holds an `AttemptActivityList`.
    pub fn attempt_activity_stream(&self) -> ChangeLogStream<AttemptOutputQuery> {
        ChangeLogStream::new(
            self.clone(),
            self.route("attempts/stream"),
            AttemptOutputQuery::default(),
            ATTEMPT_ACTIVITY_EVENT,
        )
    }

    /// `GET /v1/agents/me/signals`: follows what concerns the calling agent.
    /// Each [`Commit`](crate::Commit) holds an `AgentSignals`.
    pub fn agent_signals_stream(&self) -> ChangeLogStream<AttemptOutputQuery> {
        ChangeLogStream::new(
            self.clone(),
            self.route("agents/me/signals"),
            AttemptOutputQuery::default(),
            AGENT_SIGNALS_EVENT,
        )
    }

    /// `GET /v1/changes`, filtered across tasks.
    pub async fn find_changes(
        &self,
        query: &ListChangesQuery,
    ) -> Result<ListChangesResponse, ApiError> {
        self.send(self.http.get(self.route("changes")).query(query))
            .await
    }

    /// `GET /v1/logs`: change log entries matching `query`, newest first.
    pub async fn list_logs(&self, query: &ChangeLogQuery) -> Result<ChangeLogPage, ApiError> {
        self.send(self.http.get(self.route("logs")).query(query))
            .await
    }

    /// `GET /v1/logs/{resource}/{id}`: one resource's history, newest first.
    pub async fn resource_history(
        &self,
        resource: ResourceKind,
        id: Uuid,
        limit: u32,
    ) -> Result<ChangeLogPage, ApiError> {
        let kind = resource.aggregate_type();
        self.send(
            self.http
                .get(self.route(&format!("logs/{kind}/{id}")))
                .query(&[("limit", limit)]),
        )
        .await
    }

    /// `PATCH /v1/agents/{agent_id}`: records the harness and model an agent
    /// runs on. Operator only.
    pub async fn update_agent(
        &self,
        agent_id: AgentId,
        request: &UpdateAgentRequest,
        key: &str,
    ) -> Result<AgentResponse, ApiError> {
        let request = self
            .http
            .patch(self.route(&format!("agents/{}", agent_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `POST /v1/projects/{project_id}/agents`: registers an agent. Operator only.
    pub async fn create_agent(
        &self,
        project_id: ProjectId,
        request: &CreateAgentRequest,
        key: &str,
    ) -> Result<AgentResponse, ApiError> {
        self.mutate(&format!("projects/{}/agents", project_id.0), request, key)
            .await
    }

    /// `POST /identity/v1/agents/{agent_id}/tokens`, at the identity service
    /// through the API: issues a key, whose secret only the first answer
    /// carries; a replay under the same key omits it. Operator only.
    ///
    /// The identity service learns of an agent from the control plane's
    /// events, seconds after it is created, and answers `AGENT_UNKNOWN` until
    /// then, so this retries under the same key for up to
    /// [`AGENT_KNOWN_WITHIN`].
    pub async fn issue_agent_token(
        &self,
        agent_id: AgentId,
        request: &IssueAgentTokenRequest,
        key: &str,
    ) -> Result<AgentTokenResponse, ApiError> {
        let deadline = tokio::time::Instant::now() + AGENT_KNOWN_WITHIN;
        let mut wait = Duration::from_millis(250);
        loop {
            let call = self
                .http
                .post(self.identity_route(&format!("agents/{}/tokens", agent_id.0)))
                .json(request);
            match self.keyed(call, key).await {
                Err(error)
                    if error.code == AGENT_UNKNOWN && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(2));
                }
                answer => return answer,
            }
        }
    }

    /// `DELETE /identity/v1/agent-tokens/{token_id}`: revokes a key; access
    /// tokens already exchanged from it last until they expire. Operator only.
    pub async fn revoke_agent_token(
        &self,
        token_id: AgentTokenId,
        key: &str,
    ) -> Result<AgentTokenResponse, ApiError> {
        let request = self
            .http
            .delete(self.identity_route(&format!("agent-tokens/{}", token_id.0)));
        self.keyed(request, key).await
    }

    /// `GET /v1/projects/{project_id}/agents`: a project's agents, oldest
    /// first. Operator only.
    pub async fn list_agents(&self, project_id: ProjectId) -> Result<ListAgentsResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("projects/{}/agents", project_id.0))),
        )
        .await
    }

    /// `PUT /v1/runner-hosts/{host_id}`: registers the host the calling agent
    /// runs on, and links the agent to it. Agent tokens only.
    pub async fn register_runner_host(
        &self,
        host_id: RunnerHostId,
        request: &RegisterRunnerHostRequest,
        key: &str,
    ) -> Result<RunnerHostResponse, ApiError> {
        let request = self
            .http
            .put(self.route(&format!("runner-hosts/{}", host_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `PUT /v1/runner-hosts/{host_id}/trust`: an operator trusts a host, or
    /// stops.
    pub async fn trust_runner_host(
        &self,
        host_id: RunnerHostId,
        trusted: bool,
        key: &str,
    ) -> Result<RunnerHostResponse, ApiError> {
        let request = self
            .http
            .put(self.route(&format!("runner-hosts/{}/trust", host_id.0)))
            .json(&magentos_contracts::TrustRunnerHostRequest { trusted });
        self.keyed(request, key).await
    }

    /// `PUT /v1/runner-hosts/{host_id}/availability`: what the host's slots
    /// are doing. Agent tokens of the host's own agents only.
    pub async fn report_availability(
        &self,
        host_id: RunnerHostId,
        request: &ReportAvailabilityRequest,
        key: &str,
    ) -> Result<RunnerHostAvailability, ApiError> {
        let request = self
            .http
            .put(self.route(&format!("runner-hosts/{}/availability", host_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `GET /v1/runner-hosts`: every runner host. Administrators only.
    pub async fn runner_hosts(&self) -> Result<RunnerHostList, ApiError> {
        self.send(self.http.get(self.route("runner-hosts"))).await
    }

    /// `GET /v1/runner-hosts/{host_id}`: one runner host. Administrators only.
    pub async fn runner_host(&self, host_id: RunnerHostId) -> Result<RunnerHostResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("runner-hosts/{}", host_id.0))),
        )
        .await
    }

    /// `GET /v1/projects/{project_id}/placement-policy`: the project's
    /// latest placement policy, or the defaults as version 0. Operator only.
    pub async fn placement_policy(
        &self,
        project_id: ProjectId,
    ) -> Result<PlacementPolicyResponse, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("projects/{}/placement-policy", project_id.0))),
        )
        .await
    }

    /// `PUT /v1/projects/{project_id}/placement-policy`: sets the project's
    /// placement policy, as a new version unless it equals the latest.
    /// Operator only.
    pub async fn set_placement_policy(
        &self,
        project_id: ProjectId,
        policy: &PlacementPolicy,
        key: &str,
    ) -> Result<PlacementPolicyResponse, ApiError> {
        let request = self
            .http
            .put(self.route(&format!("projects/{}/placement-policy", project_id.0)))
            .json(policy);
        self.keyed(request, key).await
    }

    /// `POST /v1/projects/{project_id}/placement/simulate`: what the
    /// planner would reserve now, under `request.policy` or the project's
    /// own. Writes nothing. Operator only.
    pub async fn simulate_placement(
        &self,
        project_id: ProjectId,
        request: &SimulatePlacementRequest,
    ) -> Result<PlacementPlan, ApiError> {
        self.send(
            self.http
                .post(self.route(&format!("projects/{}/placement/simulate", project_id.0)))
                .json(request),
        )
        .await
    }

    /// `POST /v1/agents/{agent_id}/disable`: the identity service then stops
    /// every key of the agent. Operator only.
    pub async fn disable_agent(
        &self,
        agent_id: AgentId,
        key: &str,
    ) -> Result<AgentResponse, ApiError> {
        let request = self
            .http
            .post(self.route(&format!("agents/{}/disable", agent_id.0)));
        self.keyed(request, key).await
    }

    /// `POST /v1/tasks/{task_id}/messages`.
    pub async fn send_message(
        &self,
        task_id: TaskId,
        request: &SendMessageRequest,
        key: &str,
    ) -> Result<AttemptMessage, ApiError> {
        self.mutate(&format!("tasks/{}/messages", task_id.0), request, key)
            .await
    }

    /// `POST /v1/tasks/{task_id}/control`.
    pub async fn control_attempt(
        &self,
        task_id: TaskId,
        request: &ControlRequest,
        key: &str,
    ) -> Result<AttemptControl, ApiError> {
        self.mutate(&format!("tasks/{}/control", task_id.0), request, key)
            .await
    }

    /// `GET /v1/tasks/{task_id}/messages`.
    pub async fn attempt_messages(&self, task_id: TaskId) -> Result<AttemptMessageList, ApiError> {
        let url = self.route(&format!("tasks/{}/messages", task_id.0));
        self.send(self.http.get(url)).await
    }

    /// `GET /v1/agent-drains`.
    pub async fn agent_drains(&self) -> Result<AgentDrainList, ApiError> {
        let url = self.route("agent-drains");
        self.send(self.http.get(url)).await
    }

    /// `GET /v1/tasks/{task_id}/output`.
    pub async fn attempt_output(
        &self,
        task_id: TaskId,
        query: &AttemptOutputQuery,
    ) -> Result<AttemptOutputPage, ApiError> {
        let url = self.route(&format!("tasks/{}/output", task_id.0));
        self.send(self.http.get(url).query(query)).await
    }

    /// `POST /v1/agents/{agent_id}/commands`: drains or resumes an agent.
    pub async fn command_agent(
        &self,
        agent_id: AgentId,
        request: &AgentCommandRequest,
        key: &str,
    ) -> Result<AgentDrain, ApiError> {
        self.mutate(&format!("agents/{}/commands", agent_id.0), request, key)
            .await
    }

    /// `GET /identity/v1/agents/{agent_id}/tokens`: an agent's keys, oldest
    /// first, without their secrets. Operator only.
    pub async fn list_agent_tokens(
        &self,
        agent_id: AgentId,
    ) -> Result<ListAgentTokensResponse, ApiError> {
        self.send(
            self.http
                .get(self.identity_route(&format!("agents/{}/tokens", agent_id.0))),
        )
        .await
    }

    /// `PATCH /v1/projects/{project_id}`: renames the project or sets its
    /// lease cap. Operator only.
    pub async fn update_project(
        &self,
        project_id: ProjectId,
        request: &UpdateProjectRequest,
        key: &str,
    ) -> Result<ProjectResponse, ApiError> {
        let request = self
            .http
            .patch(self.route(&format!("projects/{}", project_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `PATCH /v1/tasks/{task_id}`: changes a task's title, description, or
    /// priority. Operator only.
    pub async fn update_task(
        &self,
        task_id: TaskId,
        request: &UpdateTaskRequest,
        key: &str,
    ) -> Result<TaskResponse, ApiError> {
        let request = self
            .http
            .patch(self.route(&format!("tasks/{}", task_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `DELETE /v1/tasks/{task_id}`.
    pub async fn delete_task(
        &self,
        task_id: TaskId,
        key: &str,
    ) -> Result<DeleteResourceResponse, ApiError> {
        let request = self
            .http
            .delete(self.route(&format!("tasks/{}", task_id.0)));
        self.keyed(request, key).await
    }

    /// `GET /v1/projects`: the first `limit` projects.
    pub async fn list_projects(&self, limit: u32) -> Result<ListProjectsResponse, ApiError> {
        self.send(
            self.http
                .get(self.route("projects"))
                .query(&[("limit", limit)]),
        )
        .await
    }

    /// `GET /v1/repositories`: the first `limit` repositories.
    pub async fn list_repositories(
        &self,
        limit: u32,
    ) -> Result<ListRepositoriesResponse, ApiError> {
        self.send(
            self.http
                .get(self.route("repositories"))
                .query(&[("limit", limit)]),
        )
        .await
    }

    /// `GET /v1/organizations`: the first `limit` organisations.
    pub async fn list_organizations(
        &self,
        limit: u32,
    ) -> Result<ListOrganizationsResponse, ApiError> {
        self.list("organizations", limit).await
    }

    /// `GET /v1/users`: the first `limit` users.
    pub async fn list_users(&self, limit: u32) -> Result<ListUsersResponse, ApiError> {
        self.list("users", limit).await
    }

    /// `GET /v1/groups`: the first `limit` groups, of every organisation.
    pub async fn list_groups(&self, limit: u32) -> Result<ListGroupsResponse, ApiError> {
        self.list("groups", limit).await
    }

    /// `GET /v1/connections`: the first `limit` connections, never with their
    /// credentials.
    pub async fn list_connections(&self, limit: u32) -> Result<ListConnectionsResponse, ApiError> {
        self.list("connections", limit).await
    }

    async fn get_scoped<T: DeserializeOwned>(
        &self,
        path: &str,
        scope: ScopeRef,
        extra: &[(&str, String)],
    ) -> Result<T, ApiError> {
        self.send(
            self.http
                .get(self.route(path))
                .query(&scope_query(scope))
                .query(extra),
        )
        .await
    }

    async fn list<T: DeserializeOwned>(&self, path: &str, limit: u32) -> Result<T, ApiError> {
        self.send(self.http.get(self.route(path)).query(&[("limit", limit)]))
            .await
    }

    /// `GET /v1/tenants`: every tenant.
    pub async fn list_tenants(&self) -> Result<magentos_contracts::ListTenantsResponse, ApiError> {
        self.send(self.http.get(self.route("tenants"))).await
    }

    /// `POST /v1/tenants`.
    pub async fn create_tenant(
        &self,
        request: &magentos_contracts::CreateTenantRequest,
        key: &str,
    ) -> Result<magentos_contracts::TenantResponse, ApiError> {
        self.mutate("tenants", request, key).await
    }

    /// `POST /v1/organizations`.
    pub async fn create_organization(
        &self,
        request: &CreateOrganizationRequest,
        key: &str,
    ) -> Result<OrganizationResponse, ApiError> {
        self.mutate("organizations", request, key).await
    }

    /// `POST /identity/v1/users`, at the identity service through the API:
    /// invites a person by email. The control plane's user follows within
    /// seconds, from the account's event. Operator only.
    pub async fn create_account(
        &self,
        request: &CreateAccountRequest,
        key: &str,
    ) -> Result<AccountResponse, ApiError> {
        let request = self.http.post(self.identity_route("users")).json(request);
        self.keyed(request, key).await
    }

    /// `GET /identity/v1/users`: every account, oldest first. Operator only.
    pub async fn list_accounts(&self) -> Result<ListAccountsResponse, ApiError> {
        self.send(self.http.get(self.identity_route("users"))).await
    }

    /// `PATCH /identity/v1/users/{user_id}`: changes an account's email or
    /// display name. Operator only.
    pub async fn update_account(
        &self,
        user_id: UserId,
        request: &UpdateAccountRequest,
        key: &str,
    ) -> Result<AccountResponse, ApiError> {
        let request = self
            .http
            .patch(self.identity_route(&format!("users/{}", user_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `POST /identity/v1/users/{user_id}/disable`: the account can no longer
    /// sign in. Operator only.
    pub async fn disable_account(
        &self,
        user_id: UserId,
        key: &str,
    ) -> Result<AccountResponse, ApiError> {
        let request = self
            .http
            .post(self.identity_route(&format!("users/{}/disable", user_id.0)));
        self.keyed(request, key).await
    }

    /// `POST /v1/groups`.
    pub async fn create_group(
        &self,
        request: &CreateGroupRequest,
        key: &str,
    ) -> Result<GroupResponse, ApiError> {
        self.mutate("groups", request, key).await
    }

    /// `PUT /v1/groups/{group_id}/members/{user_id}`: makes the user a
    /// direct member of the group. Operator only.
    pub async fn add_group_member(
        &self,
        group_id: GroupId,
        user_id: UserId,
        key: &str,
    ) -> Result<GroupMemberResponse, ApiError> {
        let path = format!("groups/{}/members/{}", group_id.0, user_id.0);
        self.keyed(self.http.put(self.route(&path)), key).await
    }

    /// `DELETE /v1/groups/{group_id}/members/{user_id}`: ends the user's
    /// direct membership; the account stays. Operator only.
    pub async fn remove_group_member(
        &self,
        group_id: GroupId,
        user_id: UserId,
        key: &str,
    ) -> Result<GroupMemberResponse, ApiError> {
        let path = format!("groups/{}/members/{}", group_id.0, user_id.0);
        self.keyed(self.http.delete(self.route(&path)), key).await
    }

    /// `GET /v1/roles`: every role, predefined first, with its permissions.
    pub async fn list_roles(&self) -> Result<ListRolesResponse, ApiError> {
        self.send(self.http.get(self.route("roles"))).await
    }

    /// `POST /v1/roles`: defines a custom role for the whole deployment.
    pub async fn create_role(
        &self,
        request: &CreateRoleRequest,
        key: &str,
    ) -> Result<RoleResponse, ApiError> {
        self.mutate("roles", request, key).await
    }

    /// `PATCH /v1/roles/{role_id}`: renames a custom role or changes what it
    /// allows, for every binding of it.
    pub async fn update_role(
        &self,
        role_id: RoleId,
        request: &UpdateRoleRequest,
        key: &str,
    ) -> Result<RoleResponse, ApiError> {
        let request = self
            .http
            .patch(self.route(&format!("roles/{}", role_id.0)))
            .json(request);
        self.keyed(request, key).await
    }

    /// `DELETE /v1/roles/{role_id}`: deletes a custom role no binding gives.
    pub async fn delete_role(&self, role_id: RoleId, key: &str) -> Result<RoleResponse, ApiError> {
        let path = format!("roles/{}", role_id.0);
        self.keyed(self.http.delete(self.route(&path)), key).await
    }

    /// `GET /v1/role-bindings`: the bindings the caller may see, narrowed by
    /// `query`.
    pub async fn list_role_bindings(
        &self,
        query: &ListRoleBindingsQuery,
    ) -> Result<ListRoleBindingsResponse, ApiError> {
        self.send(self.http.get(self.route("role-bindings")).query(query))
            .await
    }

    /// `POST /v1/role-bindings`: gives a role on an organization, a project,
    /// or an agent of one's own. The caller must hold every permission it
    /// gives there.
    pub async fn create_role_binding(
        &self,
        request: &CreateRoleBindingRequest,
        key: &str,
    ) -> Result<RoleBindingResponse, ApiError> {
        self.mutate("role-bindings", request, key).await
    }

    /// `DELETE /v1/role-bindings/{binding_id}`: takes back a role.
    pub async fn delete_role_binding(
        &self,
        binding_id: RoleBindingId,
        key: &str,
    ) -> Result<RoleBindingResponse, ApiError> {
        let path = format!("role-bindings/{}", binding_id.0);
        self.keyed(self.http.delete(self.route(&path)), key).await
    }

    /// `POST /v1/projects`.
    pub async fn create_project(
        &self,
        request: &CreateProjectRequest,
        key: &str,
    ) -> Result<ProjectResponse, ApiError> {
        self.mutate("projects", request, key).await
    }

    /// `POST /v1/repositories`.
    pub async fn create_repository(
        &self,
        request: &CreateRepositoryRequest,
        key: &str,
    ) -> Result<RepositoryResponse, ApiError> {
        self.mutate("repositories", request, key).await
    }

    /// `PATCH /v1/{resource}/{id}` with a new name: an organisation, group,
    /// connection, project, or repository. A user's name is its account's
    /// display name, changed at the identity service. Operator only.
    pub async fn rename(
        &self,
        resource: ResourceKind,
        id: Uuid,
        name: &str,
        key: &str,
    ) -> Result<Value, ApiError> {
        if resource == ResourceKind::User {
            let request = self
                .http
                .patch(self.identity_route(&format!("users/{id}")))
                .json(&UpdateAccountRequest {
                    display_name: Some(name.to_owned()),
                    ..UpdateAccountRequest::default()
                });
            return self.keyed(request, key).await;
        }
        let request = self
            .http
            .patch(self.route(&format!("{}/{id}", resource.path())))
            .json(&RenameRequest {
                name: name.to_owned(),
            });
        self.keyed(request, key).await
    }

    /// `POST /v1/groups/{group_id}/move`: re-parents a group within its
    /// organisation.
    pub async fn move_group(
        &self,
        group_id: GroupId,
        request: &MoveGroupRequest,
        key: &str,
    ) -> Result<GroupResponse, ApiError> {
        self.mutate(&format!("groups/{}/move", group_id.0), request, key)
            .await
    }

    /// `GET /v1/projects/{project_id}/move`: what moving the project to
    /// `owner` would detach, or what blocks it.
    pub async fn preview_project_move(
        &self,
        project_id: ProjectId,
        owner: &ProjectOwner,
    ) -> Result<MoveReport, ApiError> {
        let owner = match owner {
            ProjectOwner::Organization(id) => ("organization_id", id.0),
            ProjectOwner::User(id) => ("user_id", id.0),
        };
        self.send(
            self.http
                .get(self.route(&format!("projects/{}/move", project_id.0)))
                .query(&[owner]),
        )
        .await
    }

    /// `POST /v1/projects/{project_id}/move`.
    pub async fn move_project(
        &self,
        project_id: ProjectId,
        request: &MoveProjectRequest,
        key: &str,
    ) -> Result<MoveReport, ApiError> {
        self.mutate(&format!("projects/{}/move", project_id.0), request, key)
            .await
    }

    /// `GET /v1/repositories/{repository_id}/move`: what moving the
    /// repository to `project_id` would detach, or what blocks it.
    pub async fn preview_repository_move(
        &self,
        repository_id: RepositoryId,
        project_id: ProjectId,
    ) -> Result<MoveReport, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("repositories/{}/move", repository_id.0)))
                .query(&[("project_id", project_id.0)]),
        )
        .await
    }

    /// `POST /v1/repositories/{repository_id}/move`.
    pub async fn move_repository(
        &self,
        repository_id: RepositoryId,
        request: &MoveRepositoryRequest,
        key: &str,
    ) -> Result<MoveReport, ApiError> {
        self.mutate(
            &format!("repositories/{}/move", repository_id.0),
            request,
            key,
        )
        .await
    }

    /// `GET /v1/tree/{resource}/{id}`: the resource and everything it owns,
    /// which a forced delete removes or detaches.
    pub async fn resource_tree(
        &self,
        resource: ResourceKind,
        id: Uuid,
    ) -> Result<ResourceTreeResponse, ApiError> {
        let kind = resource.aggregate_type();
        self.send(self.http.get(self.route(&format!("tree/{kind}/{id}"))))
            .await
    }

    /// `DELETE /v1/{resource}/{id}`; `force` removes or detaches what the
    /// resource owns rather than refusing.
    pub async fn delete(
        &self,
        resource: ResourceKind,
        id: Uuid,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, ApiError> {
        let request = self
            .http
            .delete(self.route(&format!("{}/{id}", resource.path())))
            .query(&[("force", force)]);
        self.keyed(request, key).await
    }

    /// `GET /v1/tags/{resource}/{id}`: one resource's tags, ordered by key.
    pub async fn list_tags(
        &self,
        resource: ResourceKind,
        id: Uuid,
    ) -> Result<ListTagsResponse, ApiError> {
        let kind = resource.aggregate_type();
        self.send(self.http.get(self.route(&format!("tags/{kind}/{id}"))))
            .await
    }

    /// `PUT /v1/tags/{resource}/{id}/{tag}`; an empty `value` sets a bare tag.
    pub async fn set_tag(
        &self,
        resource: ResourceKind,
        id: Uuid,
        tag: &str,
        value: &str,
        key: &str,
    ) -> Result<TagResponse, ApiError> {
        let request = self
            .http
            .put(self.tag_route(resource, id, tag))
            .json(&SetTagRequest {
                value: value.to_owned(),
            });
        self.keyed(request, key).await
    }

    /// `DELETE /v1/tags/{resource}/{id}/{tag}`.
    pub async fn remove_tag(
        &self,
        resource: ResourceKind,
        id: Uuid,
        tag: &str,
        key: &str,
    ) -> Result<TagResponse, ApiError> {
        let request = self.http.delete(self.tag_route(resource, id, tag));
        self.keyed(request, key).await
    }

    /// `GET /v1/{organizations|users|projects|repositories}/{id}/secrets`: a scope's
    /// secrets, without their values.
    pub async fn list_secrets(&self, scope: SecretScope) -> Result<ListSecretsResponse, ApiError> {
        let path = format!("{}/{}/secrets", scope.resource().path(), scope.id());
        self.send(self.http.get(self.route(&path))).await
    }

    /// `PUT /v1/{organizations|users|projects|repositories}/{id}/secrets/{name}`: sets a
    /// secret's value, which never comes back.
    pub async fn set_secret(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        request: &SetSecretRequest,
        key: &str,
    ) -> Result<SecretResponse, ApiError> {
        let request = self
            .http
            .put(self.secret_route(scope, environment, name))
            .json(request);
        self.keyed(request, key).await
    }

    /// `DELETE /v1/{organizations|users|projects|repositories}/{id}/secrets/{name}`.
    pub async fn delete_secret(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        key: &str,
    ) -> Result<DeleteSecretResponse, ApiError> {
        let request = self
            .http
            .delete(self.secret_route(scope, environment, name));
        self.keyed(request, key).await
    }

    /// `GET /v1/tasks/{task_id}/secrets?lease_epoch=`: the values of the
    /// task's secrets, for the agent holding its lease.
    pub async fn task_secrets(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
    ) -> Result<TaskSecretsResponse, ApiError> {
        let request = self
            .http
            .get(self.route(&format!("tasks/{}/secrets", task_id.0)))
            .query(&[("lease_epoch", lease_epoch)]);
        self.send(request).await
    }

    /// `GET /v1/{organizations|users|projects|repositories}/{id}/environments`.
    pub async fn list_environments(
        &self,
        scope: SecretScope,
    ) -> Result<magentos_contracts::ListEnvironmentsResponse, ApiError> {
        let path = format!("{}/{}/environments", scope.resource().path(), scope.id());
        self.send(self.http.get(self.route(&path))).await
    }

    /// `PUT /v1/{scope}/{id}/environments/{name}`: creates an environment or
    /// changes its settings.
    pub async fn put_environment(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
        request: &magentos_contracts::PutEnvironmentRequest,
        key: &str,
    ) -> Result<magentos_contracts::EnvironmentResponse, ApiError> {
        let url = self.scoped_route(scope, "environments", name.as_str(), None);
        self.keyed(self.http.put(url).json(request), key).await
    }

    /// `DELETE /v1/{scope}/{id}/environments/{name}`: the environment, its
    /// variables, and its secrets.
    pub async fn delete_environment(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
        key: &str,
    ) -> Result<magentos_contracts::DeleteEnvironmentResponse, ApiError> {
        let url = self.scoped_route(scope, "environments", name.as_str(), None);
        self.keyed(self.http.delete(url), key).await
    }

    /// `GET /v1/{scope}/{id}/environments/{name}/history`: the revisions of an
    /// environment, newest first.
    pub async fn environment_history(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
    ) -> Result<magentos_contracts::ListEnvironmentRevisionsResponse, ApiError> {
        let url = self.scoped_route(
            scope,
            "environments",
            &format!("{}/history", name.as_str()),
            None,
        );
        self.send(self.http.get(url)).await
    }

    /// `GET /v1/{scope}/{id}/environments/{name}/history/{revision}`.
    pub async fn environment_revision(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
        revision: i64,
    ) -> Result<magentos_contracts::EnvironmentRevisionResponse, ApiError> {
        let url = self.scoped_route(
            scope,
            "environments",
            &format!("{}/history/{revision}", name.as_str()),
            None,
        );
        self.send(self.http.get(url)).await
    }

    /// `POST /v1/{scope}/{id}/environments/{name}/rollback`.
    pub async fn rollback_environment(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
        revision: i64,
        key: &str,
    ) -> Result<magentos_contracts::EnvironmentResponse, ApiError> {
        let url = self.scoped_route(
            scope,
            "environments",
            &format!("{}/rollback", name.as_str()),
            None,
        );
        self.keyed(
            self.http
                .post(url)
                .json(&magentos_contracts::RollbackEnvironmentRequest { revision }),
            key,
        )
        .await
    }

    /// `POST /v1/tasks/{task_id}/environment/changes`: an agent proposes an
    /// edit to its task's environment.
    pub async fn propose_environment_change(
        &self,
        task_id: TaskId,
        request: &magentos_contracts::ProposeEnvironmentChangeRequest,
        key: &str,
    ) -> Result<magentos_contracts::EnvironmentChangeResponse, ApiError> {
        let url = self.route(&format!("tasks/{}/environment/changes", task_id.0));
        self.keyed(self.http.post(url).json(request), key).await
    }

    /// `GET /v1/{scope}/{id}/environment-changes`.
    pub async fn list_environment_changes(
        &self,
        scope: SecretScope,
        pending_only: bool,
    ) -> Result<magentos_contracts::ListEnvironmentChangesResponse, ApiError> {
        let path = format!(
            "{}/{}/environment-changes",
            scope.resource().path(),
            scope.id()
        );
        self.send(
            self.http
                .get(self.route(&path))
                .query(&[("pending", pending_only)]),
        )
        .await
    }

    /// `POST /v1/environment-changes/{id}/approve` or `/reject`.
    pub async fn decide_environment_change(
        &self,
        change_id: magentos_contracts::EnvironmentChangeId,
        approve: bool,
        key: &str,
    ) -> Result<magentos_contracts::EnvironmentChangeResponse, ApiError> {
        let verb = if approve { "approve" } else { "reject" };
        let url = self.route(&format!("environment-changes/{}/{verb}", change_id.0));
        self.keyed(self.http.post(url), key).await
    }

    /// `GET /v1/{scope}/{id}/sync-links`.
    pub async fn list_sync_links(
        &self,
        scope: SecretScope,
    ) -> Result<magentos_contracts::ListSyncLinksResponse, ApiError> {
        let path = format!("{}/{}/sync-links", scope.resource().path(), scope.id());
        self.send(self.http.get(self.route(&path))).await
    }

    /// `POST /v1/{scope}/{id}/sync-links`.
    pub async fn create_sync_link(
        &self,
        scope: SecretScope,
        request: &magentos_contracts::CreateSyncLinkRequest,
        key: &str,
    ) -> Result<magentos_contracts::SyncLinkResponse, ApiError> {
        let path = format!("{}/{}/sync-links", scope.resource().path(), scope.id());
        self.keyed(self.http.post(self.route(&path)).json(request), key)
            .await
    }

    /// `DELETE /v1/{scope}/{id}/sync-links/{link_id}`.
    pub async fn delete_sync_link(
        &self,
        scope: SecretScope,
        link_id: magentos_contracts::SyncLinkId,
        key: &str,
    ) -> Result<magentos_contracts::DeleteSyncLinkResponse, ApiError> {
        let url = self.scoped_route(scope, "sync-links", &link_id.0.to_string(), None);
        self.keyed(self.http.delete(url), key).await
    }

    /// `POST /v1/{scope}/{id}/sync-links/{link_id}/plan`: what a run would do.
    pub async fn plan_sync_link(
        &self,
        scope: SecretScope,
        link_id: magentos_contracts::SyncLinkId,
    ) -> Result<magentos_contracts::SyncPlanResponse, ApiError> {
        let url = self.scoped_route(scope, "sync-links", &format!("{}/plan", link_id.0), None);
        self.send(self.http.post(url)).await
    }

    /// `POST /v1/{scope}/{id}/sync-links/{link_id}/run`.
    pub async fn run_sync_link(
        &self,
        scope: SecretScope,
        link_id: magentos_contracts::SyncLinkId,
        key: &str,
    ) -> Result<magentos_contracts::SyncRunResponse, ApiError> {
        let url = self.scoped_route(scope, "sync-links", &format!("{}/run", link_id.0), None);
        self.keyed(self.http.post(url), key).await
    }

    /// `GET /v1/{organizations|users|projects|repositories}/{id}/variables`.
    pub async fn list_variables(
        &self,
        scope: SecretScope,
    ) -> Result<magentos_contracts::ListVariablesResponse, ApiError> {
        let path = format!("{}/{}/variables", scope.resource().path(), scope.id());
        self.send(self.http.get(self.route(&path))).await
    }

    /// `PUT /v1/{scope}/{id}/variables/{name}`: sets a variable.
    pub async fn set_variable(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        request: &magentos_contracts::SetVariableRequest,
        key: &str,
    ) -> Result<magentos_contracts::VariableResponse, ApiError> {
        let url = self.scoped_route(scope, "variables", name.as_str(), environment);
        self.keyed(self.http.put(url).json(request), key).await
    }

    /// `DELETE /v1/{scope}/{id}/variables/{name}`.
    pub async fn delete_variable(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        key: &str,
    ) -> Result<magentos_contracts::DeleteVariableResponse, ApiError> {
        let url = self.scoped_route(scope, "variables", name.as_str(), environment);
        self.keyed(self.http.delete(url), key).await
    }

    /// `GET /v1/tasks/{task_id}/parcel?lease_epoch=&recipient=`: everything the
    /// task's agent receives, in one call. With `recipient`, the runner's
    /// public key for the attempt (64 hexadecimal characters), the secrets
    /// come sealed to it.
    pub async fn task_parcel(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
        recipient: Option<&str>,
        signature: Option<&str>,
    ) -> Result<magentos_contracts::TaskParcelResponse, ApiError> {
        let mut request = self
            .http
            .get(self.route(&format!("tasks/{}/parcel", task_id.0)))
            .query(&[("lease_epoch", lease_epoch)]);
        if let Some(recipient) = recipient {
            request = request.query(&[("recipient", recipient)]);
        }
        if let Some(signature) = signature {
            request = request.query(&[("signature", signature)]);
        }
        self.send(request).await
    }

    /// `GET /v1/tasks/{task_id}/environment?lease_epoch=`: the variables and
    /// the secrets, with their values, of the task's scopes and environment,
    /// for the agent holding its lease.
    pub async fn task_environment(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
    ) -> Result<magentos_contracts::TaskEnvironmentResponse, ApiError> {
        let request = self
            .http
            .get(self.route(&format!("tasks/{}/environment", task_id.0)))
            .query(&[("lease_epoch", lease_epoch)]);
        self.send(request).await
    }

    /// `GET /v1/tasks/{task_id}/skills?lease_epoch=`: the approved skills
    /// the agent holding the task's lease receives, with their text.
    pub async fn task_skills(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
    ) -> Result<magentos_contracts::TaskSkillsResponse, ApiError> {
        let request = self
            .http
            .get(self.route(&format!("tasks/{}/skills", task_id.0)))
            .query(&[("lease_epoch", lease_epoch)]);
        self.send(request).await
    }

    /// `GET /v1/tasks/{task_id}/instructions?lease_epoch=`: the approved
    /// blocks the agent holding the task's lease always receives, in order.
    pub async fn task_instructions(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
    ) -> Result<magentos_contracts::TaskInstructionsResponse, ApiError> {
        let request = self
            .http
            .get(self.route(&format!("tasks/{}/instructions", task_id.0)))
            .query(&[("lease_epoch", lease_epoch)]);
        self.send(request).await
    }

    /// `GET /v1/organizations/{id}/instructions`.
    pub async fn list_instructions(
        &self,
        organization_id: magentos_contracts::OrganizationId,
    ) -> Result<magentos_contracts::ListInstructionsResponse, ApiError> {
        let url = self.route(&format!("organizations/{}/instructions", organization_id.0));
        self.send(self.http.get(url)).await
    }

    /// `GET /v1/instructions/{id}`.
    pub async fn get_instruction(
        &self,
        instruction_id: Uuid,
    ) -> Result<magentos_contracts::InstructionResponse, ApiError> {
        let url = self.route(&format!("instructions/{instruction_id}"));
        self.send(self.http.get(url)).await
    }

    /// `POST /v1/organizations/{id}/instructions`: a draft.
    pub async fn create_instruction(
        &self,
        organization_id: magentos_contracts::OrganizationId,
        request: &magentos_contracts::CreateInstructionRequest,
        key: &str,
    ) -> Result<magentos_contracts::InstructionResponse, ApiError> {
        self.mutate(
            &format!("organizations/{}/instructions", organization_id.0),
            request,
            key,
        )
        .await
    }

    /// `PUT /v1/instructions/{id}`: a new body is a new version and a draft.
    pub async fn update_instruction(
        &self,
        instruction_id: Uuid,
        request: &magentos_contracts::UpdateInstructionRequest,
        key: &str,
    ) -> Result<magentos_contracts::InstructionResponse, ApiError> {
        let request = self
            .http
            .put(self.route(&format!("instructions/{instruction_id}")))
            .json(request);
        self.keyed(request, key).await
    }

    /// `DELETE /v1/instructions/{id}`.
    pub async fn delete_instruction(
        &self,
        instruction_id: Uuid,
        key: &str,
    ) -> Result<(), ApiError> {
        let request = self
            .http
            .delete(self.route(&format!("instructions/{instruction_id}")));
        self.keyed(request, key).await
    }

    /// `GET /v1/instructions/{id}/scan`.
    pub async fn scan_instruction(
        &self,
        instruction_id: Uuid,
    ) -> Result<magentos_contracts::SkillScanResponse, ApiError> {
        let url = self.route(&format!("instructions/{instruction_id}/scan"));
        self.send(self.http.get(url)).await
    }

    /// `POST /v1/instructions/{id}/approve`: the body whose hash is
    /// `content_hash`, as the operator read it.
    pub async fn approve_instruction(
        &self,
        instruction_id: Uuid,
        content_hash: &str,
        key: &str,
    ) -> Result<magentos_contracts::InstructionResponse, ApiError> {
        self.mutate(
            &format!("instructions/{instruction_id}/approve"),
            &magentos_contracts::ApproveInstructionRequest {
                content_hash: content_hash.to_owned(),
            },
            key,
        )
        .await
    }

    /// `GET /v1/instructions/{id}/assignments`.
    pub async fn instruction_assignments(
        &self,
        instruction_id: Uuid,
    ) -> Result<magentos_contracts::ListInstructionAssignmentsResponse, ApiError> {
        let url = self.route(&format!("instructions/{instruction_id}/assignments"));
        self.send(self.http.get(url)).await
    }

    /// `POST /v1/instructions/{id}/assignments`: assigns it, or locks or
    /// unlocks it at the organisation.
    pub async fn assign_instruction(
        &self,
        instruction_id: Uuid,
        assignment: &magentos_contracts::InstructionAssignment,
        key: &str,
    ) -> Result<magentos_contracts::InstructionAssignment, ApiError> {
        self.mutate(
            &format!("instructions/{instruction_id}/assignments"),
            assignment,
            key,
        )
        .await
    }

    /// `DELETE /v1/instructions/{id}/assignments/{scope}/{scope_id}`.
    pub async fn unassign_instruction(
        &self,
        instruction_id: Uuid,
        scope: magentos_contracts::Scope,
        scope_id: Uuid,
        key: &str,
    ) -> Result<magentos_contracts::InstructionAssignment, ApiError> {
        let request = self.http.delete(self.route(&format!(
            "instructions/{instruction_id}/assignments/{}/{scope_id}",
            scope.as_str()
        )));
        self.keyed(request, key).await
    }

    /// `GET /v1/instructions/effective?scope=&scope_id=`: what the tasks of a
    /// node receive, and where each block comes from.
    pub async fn scope_instructions(
        &self,
        scope: magentos_contracts::Scope,
        scope_id: Uuid,
    ) -> Result<magentos_contracts::ScopeInstructionsResponse, ApiError> {
        let request = self.http.get(self.route("instructions/effective")).query(&[
            ("scope", scope.as_str().to_owned()),
            ("scope_id", scope_id.to_string()),
        ]);
        self.send(request).await
    }

    /// `GET /v1/access/capabilities`: every capability the deployment offers.
    pub async fn access_capabilities(
        &self,
    ) -> Result<magentos_contracts::CapabilityListResponse, ApiError> {
        self.send(self.http.get(self.route("access/capabilities")))
            .await
    }

    /// `POST /v1/access/can`: may a subject use a capability, and why.
    pub async fn access_can(
        &self,
        request: &magentos_contracts::CanRequest,
    ) -> Result<magentos_contracts::CanResponse, ApiError> {
        self.send(self.http.post(self.route("access/can")).json(request))
            .await
    }

    /// `GET /v1/access/grants`: live grants, of one subject when named.
    pub async fn access_grants(
        &self,
        subject: Option<magentos_contracts::GrantSubject>,
    ) -> Result<magentos_contracts::GrantListResponse, ApiError> {
        let mut request = self.http.get(self.route("access/grants"));
        if let Some(subject) = subject {
            request = request.query(&[
                ("subject_kind", subject.kind().to_owned()),
                ("subject_id", subject.uuid().to_string()),
            ]);
        }
        self.send(request).await
    }

    /// `POST /v1/access/grants`: grants a capability.
    pub async fn grant_access(
        &self,
        request: &magentos_contracts::GrantRequest,
        key: &str,
    ) -> Result<magentos_contracts::Grant, ApiError> {
        self.mutate("access/grants", request, key).await
    }

    /// `DELETE /v1/access/grants/{grant_id}`: revokes a grant.
    pub async fn revoke_grant(
        &self,
        grant_id: Uuid,
        key: &str,
    ) -> Result<magentos_contracts::Grant, ApiError> {
        let request = self
            .http
            .delete(self.route(&format!("access/grants/{grant_id}")));
        self.keyed(request, key).await
    }

    /// `GET /v1/access/requests`: agents' requests, an agent's own.
    pub async fn access_requests(
        &self,
        status: Option<magentos_contracts::RequestStatus>,
    ) -> Result<magentos_contracts::RequestListResponse, ApiError> {
        let mut request = self.http.get(self.route("access/requests"));
        if let Some(status) = status {
            request = request.query(&[("status", status.as_str())]);
        }
        self.send(request).await
    }

    /// `GET /v1/access/requests/{request_id}`.
    pub async fn access_request(
        &self,
        request_id: Uuid,
    ) -> Result<magentos_contracts::AccessRequest, ApiError> {
        self.send(
            self.http
                .get(self.route(&format!("access/requests/{request_id}"))),
        )
        .await
    }

    /// `POST /v1/access/requests`: an agent asks for a capability it lacks.
    pub async fn request_capability(
        &self,
        request: &magentos_contracts::CapabilityRequest,
        key: &str,
    ) -> Result<magentos_contracts::AccessRequest, ApiError> {
        self.mutate("access/requests", request, key).await
    }

    /// `POST /v1/access/requests/{request_id}/answer`.
    pub async fn answer_request(
        &self,
        request_id: Uuid,
        answer: &magentos_contracts::RequestAnswer,
        key: &str,
    ) -> Result<magentos_contracts::AccessRequest, ApiError> {
        self.mutate(&format!("access/requests/{request_id}/answer"), answer, key)
            .await
    }

    /// `GET /v1/access/delegation`: whether agents may ask at a scope.
    pub async fn delegation(
        &self,
        scope: magentos_contracts::ScopeRef,
    ) -> Result<magentos_contracts::DelegationResponse, ApiError> {
        let mut request = self.http.get(self.route("access/delegation"));
        request = request.query(&[("scope", scope.scope.as_str())]);
        if let Some(id) = scope.id {
            request = request.query(&[("id", id.to_string())]);
        }
        self.send(request).await
    }

    /// `PUT /v1/access/delegation`: switches agent requests on or off.
    pub async fn set_delegation(
        &self,
        setting: &magentos_contracts::DelegationSetting,
        key: &str,
    ) -> Result<magentos_contracts::DelegationSetting, ApiError> {
        let request = self.http.put(self.route("access/delegation")).json(setting);
        self.keyed(request, key).await
    }

    /// `GET /v1/kits/catalog`: the packs, presets, and tools the deployment
    /// knows.
    pub async fn kit_catalog(&self) -> Result<magentos_contracts::KitCatalogResponse, ApiError> {
        self.send(self.http.get(self.route("kits/catalog"))).await
    }

    /// `POST /v1/kits/reload`: reads the operator's catalog documents again.
    pub async fn reload_kit_catalog(
        &self,
    ) -> Result<magentos_contracts::KitCatalogResponse, ApiError> {
        self.send(self.http.post(self.route("kits/reload"))).await
    }

    fn kit_scope_query(&self, path: &str, scope: magentos_contracts::ScopeRef) -> RequestBuilder {
        let mut request = self
            .http
            .get(self.route(path))
            .query(&[("scope", scope.scope.as_str())]);
        if let Some(id) = scope.id {
            request = request.query(&[("id", id.to_string())]);
        }
        request
    }

    /// `GET /v1/kits/settings`: a scope's latest kit settings.
    pub async fn kit_settings(
        &self,
        scope: magentos_contracts::ScopeRef,
    ) -> Result<magentos_contracts::KitSettingsResponse, ApiError> {
        self.send(self.kit_scope_query("kits/settings", scope))
            .await
    }

    /// `GET /v1/kits/layers`: the settings of a scope and every scope above.
    pub async fn kit_layers(
        &self,
        scope: magentos_contracts::ScopeRef,
    ) -> Result<magentos_contracts::KitLayersResponse, ApiError> {
        self.send(self.kit_scope_query("kits/layers", scope)).await
    }

    /// `PUT /v1/kits/settings`: sets a scope's kit settings.
    pub async fn set_kit_settings(
        &self,
        request: &magentos_contracts::SetKitSettingsRequest,
        key: &str,
    ) -> Result<magentos_contracts::KitSettingsResponse, ApiError> {
        let request = self.http.put(self.route("kits/settings")).json(request);
        self.keyed(request, key).await
    }

    /// `POST /v1/kits/profile`: what a run in a repository would be.
    pub async fn kit_profile(
        &self,
        request: &magentos_contracts::ProfileRequest,
    ) -> Result<magentos_contracts::ProfileResponse, ApiError> {
        self.send(self.http.post(self.route("kits/profile")).json(request))
            .await
    }

    /// `POST /v1/kits/images`: asks for an image of a pack at a scope.
    pub async fn request_kit_image(
        &self,
        request: &magentos_contracts::RequestImageBuild,
        key: &str,
    ) -> Result<magentos_contracts::KitImage, ApiError> {
        self.mutate("kits/images", request, key).await
    }

    /// `GET /v1/kits/images`: the images of a scope and the scopes above it.
    pub async fn kit_images(
        &self,
        scope: magentos_contracts::ScopeRef,
    ) -> Result<magentos_contracts::KitImageList, ApiError> {
        self.send(self.kit_scope_query("kits/images", scope)).await
    }

    /// `GET /v1/kits/images/{id}`.
    pub async fn kit_image(&self, id: Uuid) -> Result<magentos_contracts::KitImage, ApiError> {
        self.send(self.http.get(self.route(&format!("kits/images/{id}"))))
            .await
    }

    /// `POST /v1/kits/images/claim`: an agent that may build takes the next
    /// build of its project.
    pub async fn claim_kit_image(
        &self,
        key: &str,
    ) -> Result<Option<magentos_contracts::KitImage>, ApiError> {
        let request = self.http.post(self.route("kits/images/claim"));
        self.keyed(request, key).await
    }

    /// `POST /v1/kits/images/{id}/report`: what a build produced.
    pub async fn report_kit_image(
        &self,
        id: Uuid,
        report: &magentos_contracts::ReportImageBuild,
        key: &str,
    ) -> Result<magentos_contracts::KitImage, ApiError> {
        self.mutate(&format!("kits/images/{id}/report"), report, key)
            .await
    }

    /// `…/{scope}/{id}/{collection}/{name}`, with the environment as a query.
    fn scoped_route(
        &self,
        scope: SecretScope,
        collection: &str,
        name: &str,
        environment: Option<&EnvironmentName>,
    ) -> Url {
        let mut url = self.route(&format!(
            "{}/{}/{collection}",
            scope.resource().path(),
            scope.id()
        ));
        url.path_segments_mut()
            .expect("an http URL has path segments")
            .extend(name.split('/'));
        if let Some(environment) = environment {
            url.query_pairs_mut()
                .append_pair("environment", environment.as_str());
        }
        url
    }

    fn secret_route(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
    ) -> Url {
        let mut url = self.route(&format!(
            "{}/{}/secrets",
            scope.resource().path(),
            scope.id()
        ));
        url.path_segments_mut()
            .expect("an http URL has path segments")
            .push(name.as_str());
        if let Some(environment) = environment {
            url.query_pairs_mut()
                .append_pair("environment", environment.as_str());
        }
        url
    }

    fn tag_route(&self, resource: ResourceKind, id: Uuid, tag: &str) -> Url {
        let mut url = self.route(&format!("tags/{}/{id}", resource.aggregate_type()));
        // The tag key is the caller's; a segment keeps a `/` in it from
        // reaching another route.
        url.path_segments_mut()
            .expect("an http URL has path segments")
            .push(tag);
        url
    }

    async fn mutate<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        key: &str,
    ) -> Result<T, ApiError> {
        self.keyed(self.http.post(self.route(path)).json(body), key)
            .await
    }

    /// Sends a mutation under its idempotency key, which also labels it as the
    /// request ID: the change log then files every row the intent wrote, and
    /// its retries, under `?request_id=<key>`.
    async fn keyed<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        key: &str,
    ) -> Result<T, ApiError> {
        let mut request = request.header("Idempotency-Key", key);
        if key.len() <= MAX_REQUEST_ID_LENGTH {
            request = request.header(REQUEST_ID_HEADER, key);
        }
        self.send(request).await.map_err(|mut error| {
            if error.code == crate::API_UNREACHABLE {
                error.message.push_str("; the outcome is unknown");
            }
            error.with_key(key)
        })
    }

    /// Adds the bearer of [`ApiClient::with_token`], or else a current access
    /// token of the session; without either, the default header stays.
    pub(crate) async fn authorize(
        &self,
        request: RequestBuilder,
    ) -> Result<RequestBuilder, ApiError> {
        if let Some(bearer) = &self.bearer {
            return Ok(request.header(AUTHORIZATION, bearer.clone()));
        }
        let Some(session) = &self.session else {
            return Ok(request);
        };
        let mut value = HeaderValue::from_str(&format!("Bearer {}", session.access_token().await?))
            .map_err(|_| ApiError::validation("the access token cannot be sent in a header"))?;
        value.set_sensitive(true);
        Ok(request.header(AUTHORIZATION, value))
    }

    /// Sends a request and decodes the success body or the API's error envelope.
    async fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, ApiError> {
        let request = match self.timeout {
            Some(timeout) => request.timeout(timeout),
            None => request,
        };
        let response = self
            .authorize(request)
            .await?
            .send()
            .await
            .map_err(|error| ApiError::unreachable(error.is_timeout()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(ApiError::from_response(response).await);
        }
        let body = response
            .bytes()
            .await
            .map_err(|error| ApiError::unreachable(error.is_timeout()))?;
        // A `204 No Content` reads as `null`, which `()` accepts.
        let body: &[u8] = if body.is_empty() { b"null" } else { &body };
        serde_json::from_slice(body)
            .map_err(|_| ApiError::undecodable(status, "a body this client does not understand"))
    }
}

/// Returns the caller's idempotency key, or a fresh `<prefix>-<uuid>` for a
/// first attempt.
///
/// Retry a mutation whose outcome is uncertain with the key it ran under: the
/// API replays the first outcome instead of acting twice.
pub fn idempotency_key(provided: Option<String>, prefix: &str) -> String {
    provided.unwrap_or_else(|| format!("{prefix}-{}", Uuid::new_v4()))
}

/// An idempotency key derived from what the call is about, the same on every
/// run: two runs racing on one resource create it once, and a retry after a
/// restart replays the first outcome.
pub fn derived_key(operation: &str, parts: &[&str]) -> String {
    let mut key = format!("{operation}:{}", parts.join(":"));
    // Keys are capped at 255 bytes; names are at most 200 characters, so this
    // only trims pathological input, on a character boundary.
    while key.len() > 255 {
        key.pop();
    }
    key
}

/// Reads a lifetime such as `8h`, `30m`, `2d`, or `3600`, in seconds.
pub fn parse_lifetime(text: &str) -> Result<u32, String> {
    let text = text.trim();
    let (number, unit) = match text.char_indices().last() {
        Some((index, unit)) if unit.is_ascii_alphabetic() => (&text[..index], unit),
        _ => (text, 's'),
    };
    let factor = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return Err(format!("unknown unit {unit:?}; use s, m, h, or d")),
    };
    let number: u32 = number
        .parse()
        .map_err(|_| format!("{text:?} is not a lifetime such as 8h, 30m, or 3600"))?;
    match number.checked_mul(factor) {
        Some(0) => Err("a lifetime must be longer than zero".to_owned()),
        Some(seconds) => Ok(seconds),
        None => Err(format!("{text:?} is too long")),
    }
}

/// The Git proxy's remote for a repository of the API at `base_url`, which
/// ends in `/`.
pub fn git_remote_url(base_url: &Url, repository_id: RepositoryId) -> Url {
    let mut url = base_url.clone();
    let path = format!("{}git/{}.git", url.path(), repository_id.0);
    url.set_path(&path);
    url
}

/// The repository a Git proxy remote of the API at `base_url` names, or `None`
/// for any other remote, such as the repository's own host.
pub fn git_proxy_repository(base_url: &Url, remote: &str) -> Option<RepositoryId> {
    let remote = Url::parse(remote).ok()?;
    if remote.origin() != base_url.origin() {
        return None;
    }
    let id = remote
        .path()
        .strip_prefix(base_url.path())?
        .strip_prefix("git/")?
        .strip_suffix(".git")?;
    uuid::Uuid::parse_str(id).ok().map(RepositoryId)
}

/// The `scope` and `id` of a request that names a scope in its query.
fn scope_query(scope: ScopeRef) -> Vec<(&'static str, String)> {
    let mut query = vec![("scope", scope.scope.as_str().to_owned())];
    if let Some(id) = scope.id {
        query.push(("id", id.to_string()));
    }
    query
}

/// The path of a document, with `suffix` after its name.
fn document_path(key: &DocumentKey, suffix: &str) -> String {
    format!("documents/{}/{}{suffix}", key.kind.as_str(), key.name)
}

#[cfg(test)]
mod tests {
    use magentos_contracts::RepositoryId;
    use url::Url;

    use super::{
        derived_key, git_proxy_repository, git_remote_url, idempotency_key, parse_lifetime,
    };

    #[test]
    fn a_git_proxy_remote_names_its_repository() {
        let id = RepositoryId(uuid::Uuid::new_v4());
        for base in ["http://127.0.0.1:8080/", "https://magentos.example/api/"] {
            let base: Url = base.parse().unwrap();
            let remote = git_remote_url(&base, id);

            assert!(
                remote.as_str().ends_with(&format!("git/{}.git", id.0)),
                "{remote}"
            );
            assert_eq!(git_proxy_repository(&base, remote.as_str()), Some(id));
        }
    }

    #[test]
    fn other_remotes_name_no_proxied_repository() {
        let base: Url = "http://127.0.0.1:8080/".parse().unwrap();
        let id = uuid::Uuid::new_v4();
        for remote in [
            "https://github.com/acme/app.git".to_owned(),
            format!("http://127.0.0.1:9090/git/{id}.git"),
            format!("http://127.0.0.1:8080/git/{id}"),
            "http://127.0.0.1:8080/git/not-an-id.git".to_owned(),
            "git@github.com:acme/app.git".to_owned(),
        ] {
            assert_eq!(git_proxy_repository(&base, &remote), None, "{remote}");
        }
    }

    #[test]
    fn keeps_a_caller_supplied_key() {
        assert_eq!(
            idempotency_key(Some("retry-1".to_owned()), "claim"),
            "retry-1"
        );
    }

    #[test]
    fn generates_a_prefixed_key_when_none_is_supplied() {
        let key = idempotency_key(None, "claim");

        assert!(key.starts_with("claim-"));
        assert!(uuid::Uuid::parse_str(&key["claim-".len()..]).is_ok());
    }

    #[test]
    fn generated_keys_are_unique_per_attempt() {
        assert_ne!(
            idempotency_key(None, "claim"),
            idempotency_key(None, "claim")
        );
    }

    #[test]
    fn a_lifetime_reads_units_and_refuses_zero() {
        assert_eq!(parse_lifetime("8h"), Ok(8 * 3600));
        assert_eq!(parse_lifetime("30m"), Ok(1800));
        assert_eq!(parse_lifetime("2d"), Ok(172_800));
        assert_eq!(parse_lifetime("3600"), Ok(3600));
        assert!(parse_lifetime("0h").is_err());
        assert!(parse_lifetime("8w").is_err());
        assert!(parse_lifetime("h").is_err());
        assert!(parse_lifetime("99999999d").is_err());
    }

    #[test]
    fn a_derived_key_is_stable_and_bounded() {
        assert_eq!(
            derived_key("init-project", &["org", "app"]),
            derived_key("init-project", &["org", "app"])
        );
        assert!(derived_key("x", &[&"é".repeat(300)]).len() <= 255);
    }
}
