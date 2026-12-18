//! The eleven MCP tools and the server that exposes them.
//!
//! Each tool maps to one agent route of the API and nothing else: there is no
//! shell, SQL, credential, URL, or ref tool, and no tool takes a token.
//!
//! Tools take their arguments as a raw object and decode it themselves, with
//! the published schema generated from the same argument type. `rmcp`'s own
//! decoding would report a bad argument as unstructured text; decoding here
//! reports it as [`VALIDATION_FAILED`](magentos_client::VALIDATION_FAILED), as
//! the API does, including for an unknown argument such as a smuggled `token`.

use magentos_contracts::{
    ChangeId, ChangeIntegrationResponse, ChangeResponse, ClaimTaskRequest, ClaimTaskResponse,
    EnvironmentChangeKind, EnvironmentChangeResponse, ListChangesResponse, ListTasksResponse,
    NextTaskRequest, NextTaskResponse, ProposeChangeRequest, ProposeEnvironmentChangeRequest,
    ReleaseTaskRequest, RenewTaskRequest, RepositoryId, SecretExposure, SecretName,
    SubmitVerificationRequest, TaskDetailResponse, TaskId, TaskResponse, VerificationCheck,
    VerificationSubmission,
};
use rmcp::{
    ErrorData as McpError, Json, RoleServer, ServerHandler,
    handler::server::{common::schema_for_input, router::tool::ToolRouter, wrapper::Parameters},
    model::{
        CallToolResult, GetPromptRequestParams, GetPromptResponse, Implementation, JsonObject,
        ListPromptsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use magentos_client::{ApiClient, ApiError, TaskFilter, idempotency_key};

use crate::{
    guidance::{self, Next, WORKFLOW, WORKFLOW_PROMPT},
    schema::{self, FieldProblem},
    streamable_http::AgentToken,
};

/// Result of a mutation, together with the key that makes it safe to retry and
/// the call to make next.
#[derive(Debug, Deserialize, JsonSchema, Serialize)]
pub struct Mutation<T> {
    /// Key this call ran under. Retrying with it returns this same outcome.
    pub idempotency_key: String,
    /// The API's response.
    #[serde(flatten)]
    pub result: T,
    /// The call to make after this one, when there is an obvious one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

/// Arguments of `task_list`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskListArgs {
    /// Only tasks of this repository.
    #[serde(default)]
    pub repository_id: Option<RepositoryId>,
    /// Only this status, such as `ready`.
    #[serde(default)]
    pub status: Option<String>,
    /// Only this `key` or `key=value` tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Most tasks to return.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Arguments of `task_get`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskGetArgs {
    /// Task to read.
    pub task_id: TaskId,
}

/// Arguments of `task_next`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskNextArgs {
    /// Lease seconds; default the longest allowed.
    #[serde(default)]
    pub requested_lease_seconds: Option<u32>,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `task_claim`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskClaimArgs {
    /// A `ready` task.
    pub task_id: TaskId,
    /// Lease seconds; default the longest allowed.
    #[serde(default)]
    pub requested_lease_seconds: Option<u32>,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `task_renew`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskRenewArgs {
    /// Task to renew.
    pub task_id: TaskId,
    /// From `task_claim`.
    pub lease_epoch: i64,
    /// New lease seconds; default the longest allowed.
    #[serde(default)]
    pub requested_lease_seconds: Option<u32>,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `task_release`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskReleaseArgs {
    /// Task to give back.
    pub task_id: TaskId,
    /// From `task_claim`.
    pub lease_epoch: i64,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `verification_submit`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerificationSubmitArgs {
    /// Your test or review task.
    pub task_id: TaskId,
    /// From `task_claim`.
    pub lease_epoch: i64,
    /// `test` or `review`.
    pub role: String,
    /// Full SHA you checked.
    pub commit_sha: String,
    /// Review: whether you approve.
    #[serde(default)]
    pub approved: Option<bool>,
    /// Review: the issues.
    #[serde(default)]
    pub findings: Vec<String>,
    /// Test: every check so far.
    #[serde(default)]
    pub checks: Vec<VerificationCheckArg>,
    /// Test: ran in a fresh container.
    #[serde(default)]
    pub container: bool,
    /// Test: the last report.
    #[serde(default)]
    pub done: bool,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `capability_request`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRequestArgs {
    /// Such as `io.magentos.exec.network`.
    pub capability: String,
    /// Why.
    pub reason: String,
    /// Such as `{"hosts":["pypi.org"]}`.
    #[serde(default)]
    pub limits: Option<serde_json::Map<String, serde_json::Value>>,
    /// Your task.
    #[serde(default)]
    pub task_id: Option<TaskId>,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// A request for a capability, as `capability_request` answers.
#[derive(Debug, Deserialize, JsonSchema, Serialize)]
pub struct CapabilityRequested {
    /// The request.
    pub request_id: String,
    /// `pending` until a person answers.
    pub status: String,
}

/// One check of a test.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerificationCheckArg {
    /// Its name.
    pub name: String,
    /// `running`, `passed`, `failed`, or `skipped`.
    pub status: String,
    /// Its last output lines.
    #[serde(default)]
    pub tail: String,
    /// Milliseconds.
    #[serde(default)]
    pub duration_ms: u64,
}

/// Arguments of `change_propose`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeProposeArgs {
    /// Task the result belongs to.
    pub task_id: TaskId,
    /// From `task_claim`.
    pub lease_epoch: i64,
    /// Full SHA of the result commit, already pushed to `branch`.
    pub result_sha: String,
    /// `magentos/<task_id>-e<lease_epoch>`, without `refs/heads/`.
    pub branch: String,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `environment_change_propose`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentChangeProposeArgs {
    /// Task whose environment the edit is for.
    pub task_id: TaskId,
    /// From `task_claim`.
    pub lease_epoch: i64,
    /// `set_variable`, `delete_variable`, or `request_secret`.
    pub kind: String,
    /// The variable or the secret, upper-case such as `RUST_LOG`.
    pub name: String,
    /// The new value of a variable; only with `set_variable`.
    #[serde(default)]
    pub value: Option<String>,
    /// `checks` or `harness`; `harness` when absent.
    #[serde(default)]
    pub exposure: Option<String>,
    /// Why, for the person who decides.
    #[serde(default)]
    pub note: Option<String>,
    /// To retry an earlier attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// What `environment_change_propose` answers: the proposal, waiting for a person.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentChangeAck {
    /// The proposal's identifier.
    pub change_id: String,
    /// `pending` until a person decides.
    pub status: String,
}

/// Arguments of `change_get`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeGetArgs {
    /// Change to read.
    pub change_id: ChangeId,
}

/// Arguments of `change_list`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeListArgs {
    /// Task whose changes to list.
    pub task_id: TaskId,
}

/// Whose token the tools call the API with.
#[derive(Clone)]
enum Identity {
    /// The one token the process was started with (stdio).
    Process,
    /// The token of each request, as the HTTP front door validated it.
    Request,
}

/// The MCP server: the nine tools over one API client.
#[derive(Clone)]
pub struct MagentosTools {
    api: ApiClient,
    identity: Identity,
    tool_router: ToolRouter<Self>,
}

/// Input schema of a tool, generated from its argument type and compacted for
/// a small model (see [`schema::compact`]).
fn input<T: JsonSchema + 'static>() -> std::sync::Arc<JsonObject> {
    let schema = schema_for_input::<T>().expect("tool arguments are JSON objects");
    std::sync::Arc::new(schema::compact((*schema).clone()))
}

#[tool_router(router = tool_router)]
impl MagentosTools {
    /// Builds the server over a client that carries the agent's token, as for
    /// stdio, where one process is one agent.
    pub fn new(api: ApiClient) -> Self {
        Self {
            api,
            identity: Identity::Process,
            tool_router: Self::router(),
        }
    }

    /// Builds the server for HTTP, where one process serves many agents: `api`
    /// carries no token, and each call uses the token of its own request.
    pub fn per_request(api: ApiClient) -> Self {
        Self {
            api,
            identity: Identity::Request,
            tool_router: Self::router(),
        }
    }

    /// The client to call the API with for this request: under the agent's own
    /// token, never another request's.
    fn client(&self, context: &RequestContext<RoleServer>) -> Result<ApiClient, CallToolResult> {
        match self.identity {
            Identity::Process => Ok(self.api.clone()),
            Identity::Request => {
                let token = context
                    .extensions
                    .get::<axum::http::request::Parts>()
                    .and_then(|parts| parts.extensions.get::<AgentToken>())
                    .ok_or_else(|| unauthenticated("the request carries no agent token"))?;
                self.api
                    .with_token(token.expose())
                    .map_err(|_| unauthenticated("the agent token cannot be sent"))
            }
        }
    }

    /// The tools with the lean `tools/list` a small model can afford: input
    /// schemas only. Results are described in each tool's text and in
    /// `docs/MCP.md`, because a generated output schema is several times the
    /// size of everything else in the list and a model does not need it.
    fn router() -> ToolRouter<Self> {
        let mut router = Self::tool_router();
        for route in router.map.values_mut() {
            route.attr.output_schema = None;
        }
        router
    }

    /// Lists your project's tasks, oldest first, each with its lease. Call this
    /// to find a task with status `ready` to claim.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<TaskListArgs>()
    )]
    async fn task_list(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<ListTasksResponse>, CallToolResult> {
        let api = self.client(&context)?;
        let args: TaskListArgs = decode(raw)?;
        let filter = TaskFilter {
            repository_id: args.repository_id,
            status: args.status,
            tag: args.tag,
            limit: args.limit,
            ..TaskFilter::default()
        };
        answer("task_list", api.list_tasks(&filter).await)
    }

    /// Reads one task with its repository and lease. Call this to check a task
    /// before claiming it (free when `status` is `ready`), or after an error.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<TaskGetArgs>()
    )]
    async fn task_get(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<TaskDetailResponse>, CallToolResult> {
        let api = self.client(&context)?;
        let args: TaskGetArgs = decode(raw)?;
        answer("task_get", api.get_task(args.task_id).await)
    }

    /// Claims the best ready task; returns its lease and detail, or
    /// `claimed: null`. Call this to start work, then keep `lease_epoch`.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskNextArgs>()
    )]
    async fn task_next(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<NextTaskResponse>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: TaskNextArgs = decode(raw)?;
        let key = key_for("task_next", args.idempotency_key);
        let request = NextTaskRequest {
            requested_lease_seconds: args.requested_lease_seconds,
            // An MCP agent works wherever its project's tasks are.
            repository_id: None,
            proxied_repositories_only: false,
        };
        mutation(
            "task_next",
            key.clone(),
            api.next_task(&request, &key).await,
            |next| {
                Some(match &next.claimed {
                    Some(claimed) => Next::renew(
                        claimed.lease.task_id,
                        claimed.lease.lease_epoch,
                        claimed.lease.renew_before,
                    ),
                    None => Next::wait_then_retry(),
                })
            },
        )
    }

    /// Claims a ready task. Returns `lease_epoch`, `expires_at`, `renew_before`
    /// and `next`. Call this once to start work, then keep `lease_epoch`.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskClaimArgs>()
    )]
    async fn task_claim(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<ClaimTaskResponse>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: TaskClaimArgs = decode(raw)?;
        let key = key_for("task_claim", args.idempotency_key);
        let request = ClaimTaskRequest {
            requested_lease_seconds: args.requested_lease_seconds,
        };
        let task_id = args.task_id;
        mutation(
            "task_claim",
            key.clone(),
            api.claim_task(task_id, &request, &key).await,
            |lease| Some(Next::renew(task_id, lease.lease_epoch, lease.renew_before)),
        )
    }

    /// Extends the lease you hold. Returns the new `expires_at` and
    /// `renew_before`. Call this before `renew_before` while you work.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskRenewArgs>()
    )]
    async fn task_renew(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<ClaimTaskResponse>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: TaskRenewArgs = decode(raw)?;
        let key = key_for("task_renew", args.idempotency_key);
        let request = RenewTaskRequest {
            lease_epoch: args.lease_epoch,
            requested_lease_seconds: args.requested_lease_seconds,
        };
        let task_id = args.task_id;
        mutation(
            "task_renew",
            key.clone(),
            api.renew_task(task_id, &request, &key).await,
            |lease| Some(Next::renew(task_id, lease.lease_epoch, lease.renew_before)),
        )
    }

    /// Gives the task back so another agent can claim it. Call this if you
    /// cannot finish.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskReleaseArgs>()
    )]
    async fn task_release(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<TaskResponse>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: TaskReleaseArgs = decode(raw)?;
        let key = key_for("task_release", args.idempotency_key);
        let request = ReleaseTaskRequest {
            lease_epoch: args.lease_epoch,
        };
        mutation(
            "task_release",
            key.clone(),
            api.release_task(args.task_id, &request, &key).await,
            |_| Some(Next::find_work()),
        )
    }

    /// Proposes your pushed commit as the task's result. Call this once the
    /// work is pushed; if the outcome is uncertain, use `change_list`.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<ChangeProposeArgs>()
    )]
    async fn change_propose(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<ChangeResponse>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: ChangeProposeArgs = decode(raw)?;
        let key = key_for("change_propose", args.idempotency_key);
        let request = ProposeChangeRequest {
            lease_epoch: args.lease_epoch,
            result_sha: args.result_sha,
            branch: args.branch,
        };
        mutation(
            "change_propose",
            key.clone(),
            api.propose_change(args.task_id, &request, &key).await,
            |change| Some(Next::check_change(change.id)),
        )
    }

    /// Proposes an edit to the task's environment: set or delete a variable, or
    /// ask for a secret by name. A person decides; nothing changes until they
    /// approve, and you never supply a secret's value.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<EnvironmentChangeProposeArgs>()
    )]
    async fn environment_change_propose(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<EnvironmentChangeAck>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: EnvironmentChangeProposeArgs = decode(raw)?;
        let key = key_for("environment_change_propose", args.idempotency_key);
        let name =
            SecretName::new(args.name).map_err(|error| schema_error("name", &error.to_string()))?;
        let kind = EnvironmentChangeKind::parse(&args.kind).ok_or_else(|| {
            schema_error("kind", "set_variable, delete_variable, or request_secret")
        })?;
        let exposure = args
            .exposure
            .map(|exposure| {
                SecretExposure::parse(&exposure)
                    .ok_or_else(|| schema_error("exposure", "checks or harness"))
            })
            .transpose()?;
        let request = ProposeEnvironmentChangeRequest {
            lease_epoch: args.lease_epoch,
            kind,
            name,
            value: args.value,
            exposure,
            note: args.note,
        };
        mutation(
            "environment_change_propose",
            key.clone(),
            api.propose_environment_change(args.task_id, &request, &key)
                .await
                .map(|change| EnvironmentChangeAck {
                    change_id: change.id.0.to_string(),
                    status: change.status.as_str().to_owned(),
                }),
            |_| None,
        )
    }

    /// Reports your test (`done: true` on the last) or review. Call this to finish it.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<VerificationSubmitArgs>()
    )]
    async fn verification_submit(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<ChangeIntegrationResponse>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: VerificationSubmitArgs = decode(raw)?;
        let key = key_for("verification_submit", args.idempotency_key);
        let submission = match args.role.as_str() {
            "test" => VerificationSubmission::Test {
                commit_sha: args.commit_sha,
                container: args.container,
                checks: args
                    .checks
                    .into_iter()
                    .map(|check| {
                        serde_json::from_value(serde_json::json!({
                            "name": check.name,
                            "status": check.status,
                            "tail": check.tail,
                            "duration_ms": check.duration_ms,
                        }))
                        .map_err(|error| schema_error("checks", &error.to_string()))
                    })
                    .collect::<Result<Vec<VerificationCheck>, _>>()?,
                image_digest: None,
                done: args.done,
            },
            "review" => VerificationSubmission::Review {
                commit_sha: args.commit_sha,
                approved: args.approved.unwrap_or(false),
                findings: args.findings,
            },
            _ => return Err(schema_error("role", "must be test or review")),
        };
        let request = SubmitVerificationRequest {
            lease_epoch: args.lease_epoch,
            submission,
        };
        mutation(
            "verification_submit",
            key.clone(),
            api.submit_verification(args.task_id, &request, &key).await,
            |_| Some(Next::find_work()),
        )
    }

    /// Call this once when a command needs a capability you lack; a person decides.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<CapabilityRequestArgs>()
    )]
    async fn capability_request(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<Mutation<CapabilityRequested>>, CallToolResult> {
        let api = self.client(&context)?;
        let args: CapabilityRequestArgs = decode(raw)?;
        let key = key_for("capability_request", args.idempotency_key);
        let params: magentos_contracts::Params = match args.limits {
            Some(limits) => serde_json::from_value(serde_json::Value::Object(limits))
                .map_err(|error| schema_error("limits", &error.to_string()))?,
            None => magentos_contracts::Params::none(),
        };
        let request = magentos_contracts::CapabilityRequest {
            capability: args.capability,
            params,
            reason: args.reason,
            task_id: args.task_id,
            scope: None,
        };
        mutation(
            "capability_request",
            key.clone(),
            api.request_capability(&request, &key)
                .await
                .map(|made| CapabilityRequested {
                    request_id: made.id.to_string(),
                    status: made.status.as_str().to_owned(),
                }),
            |_| None,
        )
    }

    /// Reads one proposed change and its state. Call this to see whether your
    /// change was accepted.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<ChangeGetArgs>()
    )]
    async fn change_get(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<ChangeResponse>, CallToolResult> {
        let api = self.client(&context)?;
        let args: ChangeGetArgs = decode(raw)?;
        answer("change_get", api.get_change(args.change_id).await)
    }

    /// Lists a task's changes, including stale and rejected ones. Call this to
    /// find a change whose answer you lost.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<ChangeListArgs>()
    )]
    async fn change_list(
        &self,
        Parameters(raw): Parameters<JsonObject>,
        context: RequestContext<RoleServer>,
    ) -> Result<Json<ListChangesResponse>, CallToolResult> {
        let api = self.client(&context)?;
        let args: ChangeListArgs = decode(raw)?;
        answer("change_list", api.list_changes(args.task_id).await)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for MagentosTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new("magentos", env!("CARGO_PKG_VERSION")))
        .with_instructions(WORKFLOW)
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::with_all_items(vec![
            guidance::workflow_prompt(),
        ]))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        if request.name == WORKFLOW_PROMPT {
            Ok(guidance::workflow_prompt_text().into())
        } else {
            Err(McpError::invalid_params(
                format!(
                    "no prompt {}; the only one is {WORKFLOW_PROMPT}",
                    request.name
                ),
                None,
            ))
        }
    }
}

/// Decodes a tool's arguments, refusing unknown ones. A refusal names the
/// argument, what it should have been, and what it was.
fn decode<T: DeserializeOwned + JsonSchema + 'static>(
    raw: JsonObject,
) -> Result<T, CallToolResult> {
    let schema = input::<T>();
    match serde_json::from_value(serde_json::Value::Object(raw.clone())) {
        Ok(args) => Ok(args),
        Err(error) => Err(refusal(
            schema::diagnose(&schema, &raw),
            &format!("invalid arguments: {error}"),
        )),
    }
}

/// A refused argument, named, with why.
fn schema_error(field: &str, message: &str) -> CallToolResult {
    refusal(
        Some(FieldProblem {
            field: field.to_owned(),
            expected: message.to_owned(),
            received: "something else".to_owned(),
        }),
        message,
    )
}

/// The caller's key, or a fresh `mcp-<tool>-<uuid>` for a first attempt.
fn key_for(tool: &str, provided: Option<String>) -> String {
    idempotency_key(provided, &format!("mcp-{tool}"))
}

fn answer<T>(tool: &str, result: Result<T, ApiError>) -> Result<Json<T>, CallToolResult> {
    result.map(Json).map_err(|error| failure(tool, error))
}

/// A successful mutation with its key and the call to make next.
fn mutation<T>(
    tool: &str,
    idempotency_key: String,
    result: Result<T, ApiError>,
    next: impl FnOnce(&T) -> Option<Next>,
) -> Result<Json<Mutation<T>>, CallToolResult> {
    answer(
        tool,
        result.map(|result| Mutation {
            idempotency_key,
            next: next(&result),
            result,
        }),
    )
}

/// An error result as a model reads it: the API's error, plus which argument
/// was wrong when the caller refused it, plus what to do about it.
#[derive(Debug, Serialize)]
struct ToolError {
    #[serde(flatten)]
    error: ApiError,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    received: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'static str>,
}

/// A tool error: `isError: true` with the error as structured content.
fn failure(tool: &str, error: ApiError) -> CallToolResult {
    let hint = guidance::hint(tool, &error);
    reply(ToolError {
        error,
        field: None,
        expected: None,
        received: None,
        hint,
    })
}

/// A call with no usable agent token, which the API would refuse the same way.
fn unauthenticated(message: &str) -> CallToolResult {
    failure(
        "",
        ApiError {
            code: "UNAUTHENTICATED".to_owned(),
            message: message.to_owned(),
            retryable: false,
            http_status: Some(401),
            retry_after_seconds: None,
            idempotency_key: None,
        },
    )
}

/// A refused call: `VALIDATION_FAILED` naming the argument, or, when no single
/// argument explains it, the parser's own `fallback` message.
fn refusal(problem: Option<FieldProblem>, fallback: &str) -> CallToolResult {
    let Some(FieldProblem {
        field,
        expected,
        received,
    }) = problem
    else {
        return reply(ToolError {
            error: ApiError::validation(fallback),
            field: None,
            expected: None,
            received: None,
            hint: None,
        });
    };
    let sentence = if expected.ends_with('.') {
        expected.clone()
    } else {
        format!("{expected}.")
    };
    reply(ToolError {
        error: ApiError::validation(format!(
            "invalid argument `{field}`. Expected: {sentence} Received: {received}."
        )),
        field: Some(field),
        expected: Some(expected),
        received: Some(received),
        hint: None,
    })
}

fn reply(error: ToolError) -> CallToolResult {
    CallToolResult::structured_error(
        serde_json::to_value(error).expect("a tool error always serializes"),
    )
}

#[cfg(test)]
mod tests {
    use rmcp::model::Tool;
    use serde_json::Value;

    use super::MagentosTools;

    fn tools() -> Vec<Tool> {
        MagentosTools::router().list_all()
    }

    fn tool(name: &str) -> Tool {
        tools()
            .into_iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("no tool {name}"))
    }

    fn properties(tool: &Tool) -> Vec<String> {
        tool.input_schema["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn required(tool: &Tool) -> Vec<String> {
        tool.input_schema
            .get("required")
            .and_then(Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .map(|name| name.as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A model reads the whole list on every session, so it has a budget.
    const TOOL_LIST_TOKEN_BUDGET: usize = 2_500;

    /// A deliberately pessimistic count: JSON with identifiers and punctuation
    /// costs a model about one token per three bytes.
    fn estimated_tokens(text: &str) -> usize {
        text.len().div_ceil(3)
    }

    #[test]
    fn the_tool_list_fits_the_token_budget() {
        let listed = serde_json::to_string(&tools()).unwrap();

        assert!(
            estimated_tokens(&listed) <= TOOL_LIST_TOKEN_BUDGET,
            "tools/list is about {} tokens ({} bytes), over the {TOOL_LIST_TOKEN_BUDGET} budget; \
             shorten a description or an argument, do not raise the budget",
            estimated_tokens(&listed),
            listed.len()
        );
    }

    #[test]
    fn every_tool_says_what_it_is_for_and_when_to_call_it() {
        for tool in tools() {
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(
                description.contains("Call this") || description.contains("call this"),
                "{} does not say when to call it: {description}",
                tool.name
            );
            assert!(description.len() <= 220, "{}: {description}", tool.name);
        }
    }

    #[test]
    fn schemas_carry_no_boilerplate_a_model_would_have_to_read() {
        for tool in tools() {
            let schema = serde_json::to_string(&tool.input_schema).unwrap();
            for noise in ["$schema", "$defs", "$ref", "\"default\":null", "\"title\""] {
                assert!(
                    !schema.contains(noise),
                    "{} has {noise}: {schema}",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn exactly_the_eleven_agent_tools_are_listed() {
        let mut names: Vec<_> = tools().into_iter().map(|tool| tool.name).collect();
        names.sort();

        assert_eq!(
            names,
            [
                "capability_request",
                "change_get",
                "change_list",
                "change_propose",
                "environment_change_propose",
                "task_claim",
                "task_get",
                "task_list",
                "task_next",
                "task_release",
                "task_renew",
                "verification_submit",
            ]
        );
    }

    #[test]
    fn no_tool_takes_a_token_url_sql_or_shell_argument() {
        for tool in tools() {
            for property in properties(&tool) {
                let property = property.to_ascii_lowercase();
                for forbidden in [
                    "token",
                    "url",
                    "sql",
                    "query",
                    "shell",
                    "command",
                    "credential",
                    "secret",
                    "ref",
                ] {
                    assert!(
                        !property.contains(forbidden),
                        "{} takes {property}",
                        tool.name
                    );
                }
            }
        }
    }

    #[test]
    fn every_mutation_but_claim_and_next_is_fenced_by_task_and_epoch() {
        for name in [
            "task_renew",
            "task_release",
            "change_propose",
            "environment_change_propose",
            "verification_submit",
        ] {
            let required = required(&tool(name));
            assert!(required.contains(&"task_id".to_owned()), "{name}");
            assert!(required.contains(&"lease_epoch".to_owned()), "{name}");
        }
        let claim = tool("task_claim");
        assert_eq!(required(&claim), ["task_id"], "a claim has no epoch yet");
        assert!(!properties(&claim).contains(&"lease_epoch".to_owned()));
        let next = tool("task_next");
        assert!(required(&next).is_empty(), "the server picks the task");
        assert!(!properties(&next).contains(&"task_id".to_owned()));
    }

    #[test]
    fn every_mutation_accepts_a_key_and_reads_are_marked_read_only() {
        for tool in tools() {
            let read_only = tool
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.read_only_hint)
                .unwrap_or(false);
            let takes_key = properties(&tool).contains(&"idempotency_key".to_owned());
            assert_ne!(read_only, takes_key, "{}", tool.name);
            assert!(
                !required(&tool).contains(&"idempotency_key".to_owned()),
                "{}",
                tool.name
            );
        }
    }

    #[test]
    fn schemas_refuse_unknown_arguments_and_the_list_leaves_out_output_schemas() {
        for tool in tools() {
            assert_eq!(
                tool.input_schema.get("additionalProperties"),
                Some(&Value::Bool(false)),
                "{}",
                tool.name
            );
            assert!(tool.output_schema.is_none(), "{}", tool.name);
        }
        let claim = tool("task_claim");
        let description = claim.description.unwrap();
        assert!(description.contains("lease_epoch"));
        assert!(description.contains("renew_before"));
    }
}
