//! The eight MCP tools and the server that exposes them.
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
    ChangeId, ChangeResponse, ClaimTaskRequest, ClaimTaskResponse, ListChangesResponse,
    ListTasksResponse, ProposeChangeRequest, ReleaseTaskRequest, RenewTaskRequest, RepositoryId,
    TaskDetailResponse, TaskId, TaskResponse,
};
use rmcp::{
    Json, ServerHandler,
    handler::server::{common::schema_for_input, router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, Implementation, JsonObject, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use magentos_client::{ApiClient, ApiError, TaskFilter, idempotency_key};

/// Lease length a claim or renewal asks for when the agent names none. The
/// server caps every lease at this value.
pub const DEFAULT_LEASE_SECONDS: u32 = 300;

const INSTRUCTIONS: &str = "\
Magentos coordinates coding tasks between agents. Work on a task only while you hold its lease:
1. task_list or task_get to find a ready task; task_claim it and keep the returned lease_epoch.
2. Call task_renew before the lease expires (expires_at) while you work.
3. Push your result commit to a branch, then change_propose it with the same lease_epoch.
   Or task_release the task if you give up.
Every mutation returns an idempotency_key. If a call fails with retryable: true or its outcome \
is unknown, retry it with that same idempotency_key: a repeat returns the original outcome \
instead of acting twice. Never retry with a new key after an uncertain change_propose: use \
change_list to find the change you already created.";

/// Result of a mutation, together with the key that makes it safe to retry.
#[derive(Debug, Deserialize, JsonSchema, Serialize)]
pub struct Mutation<T> {
    /// Key this call ran under. Retrying with it returns this same outcome.
    pub idempotency_key: String,
    /// The API's response.
    #[serde(flatten)]
    pub result: T,
}

/// Arguments of `task_list`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskListArgs {
    /// Only tasks of this repository.
    #[serde(default)]
    pub repository_id: Option<RepositoryId>,
    /// Only tasks in this state, such as `ready` or `claimed`.
    #[serde(default)]
    pub status: Option<String>,
    /// Only tasks carrying this `key` or `key=value` tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Maximum number of tasks; the server applies a default and a cap.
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

/// Arguments of `task_claim`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskClaimArgs {
    /// Task to claim. It must be `ready`.
    pub task_id: TaskId,
    /// Lease length in seconds, at most 300; defaults to 300.
    #[serde(default)]
    pub requested_lease_seconds: Option<u32>,
    /// Key of an earlier attempt to retry; omit it on a first attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `task_renew`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskRenewArgs {
    /// Task whose lease to extend.
    pub task_id: TaskId,
    /// `lease_epoch` returned by the claim.
    pub lease_epoch: i64,
    /// New lease length from now, in seconds, at most 300; defaults to 300.
    #[serde(default)]
    pub requested_lease_seconds: Option<u32>,
    /// Key of an earlier attempt to retry; omit it on a first attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `task_release`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskReleaseArgs {
    /// Task to give back.
    pub task_id: TaskId,
    /// `lease_epoch` returned by the claim.
    pub lease_epoch: i64,
    /// Key of an earlier attempt to retry; omit it on a first attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Arguments of `change_propose`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeProposeArgs {
    /// Task the result belongs to.
    pub task_id: TaskId,
    /// `lease_epoch` returned by the claim.
    pub lease_epoch: i64,
    /// Full SHA of the result commit, already pushed to `branch`.
    pub result_sha: String,
    /// Short branch name that carries the result, without `refs/heads/`.
    pub branch: String,
    /// Key of an earlier attempt to retry; omit it on a first attempt.
    #[serde(default)]
    pub idempotency_key: Option<String>,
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

/// The MCP server: the eight tools over one API client.
#[derive(Clone)]
pub struct MagentosTools {
    api: ApiClient,
    tool_router: ToolRouter<Self>,
}

/// Input schema of a tool, generated from its argument type.
fn input<T: JsonSchema + 'static>() -> std::sync::Arc<JsonObject> {
    schema_for_input::<T>().expect("tool arguments are JSON objects")
}

#[tool_router(router = tool_router)]
impl MagentosTools {
    /// Builds the server over a client for the configured API.
    pub fn new(api: ApiClient) -> Self {
        Self {
            api,
            tool_router: Self::tool_router(),
        }
    }

    /// Lists tasks of your project, oldest first, optionally filtered by
    /// repository, state, or tag.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<TaskListArgs>()
    )]
    async fn task_list(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<ListTasksResponse>, CallToolResult> {
        let args: TaskListArgs = decode(raw)?;
        let filter = TaskFilter {
            repository_id: args.repository_id,
            status: args.status,
            tag: args.tag,
            limit: args.limit,
            ..TaskFilter::default()
        };
        answer(self.api.list_tasks(&filter).await)
    }

    /// Reads a task with its repository and lease. After a release or expiry
    /// the lease still shows the last holder with a past `expires_at`: the
    /// task is free to claim when its `status` is `ready`.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<TaskGetArgs>()
    )]
    async fn task_get(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<TaskDetailResponse>, CallToolResult> {
        let args: TaskGetArgs = decode(raw)?;
        answer(self.api.get_task(args.task_id).await)
    }

    /// Claims a ready task and returns its lease. Keep `lease_epoch`: every
    /// later call on the task needs it. If the outcome is uncertain, retry
    /// with the returned `idempotency_key`.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskClaimArgs>()
    )]
    async fn task_claim(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<Mutation<ClaimTaskResponse>>, CallToolResult> {
        let args: TaskClaimArgs = decode(raw)?;
        let key = key_for("task_claim", args.idempotency_key);
        let request = ClaimTaskRequest {
            requested_lease_seconds: args
                .requested_lease_seconds
                .unwrap_or(DEFAULT_LEASE_SECONDS),
        };
        mutation(
            key.clone(),
            self.api.claim_task(args.task_id, &request, &key).await,
        )
    }

    /// Extends the lease you hold on a task. If the outcome is uncertain, retry
    /// with the returned `idempotency_key`.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskRenewArgs>()
    )]
    async fn task_renew(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<Mutation<ClaimTaskResponse>>, CallToolResult> {
        let args: TaskRenewArgs = decode(raw)?;
        let key = key_for("task_renew", args.idempotency_key);
        let request = RenewTaskRequest {
            lease_epoch: args.lease_epoch,
            requested_lease_seconds: args
                .requested_lease_seconds
                .unwrap_or(DEFAULT_LEASE_SECONDS),
        };
        mutation(
            key.clone(),
            self.api.renew_task(args.task_id, &request, &key).await,
        )
    }

    /// Gives a claimed task back so another agent can claim it. If the outcome
    /// is uncertain, retry with the returned `idempotency_key`.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<TaskReleaseArgs>()
    )]
    async fn task_release(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<Mutation<TaskResponse>>, CallToolResult> {
        let args: TaskReleaseArgs = decode(raw)?;
        let key = key_for("task_release", args.idempotency_key);
        let request = ReleaseTaskRequest {
            lease_epoch: args.lease_epoch,
        };
        mutation(
            key.clone(),
            self.api.release_task(args.task_id, &request, &key).await,
        )
    }

    /// Proposes the result commit you pushed to a branch as the task's change.
    /// Magentos checks with the Git host that the branch carries it. If the
    /// outcome is uncertain, retry with the returned `idempotency_key`, or call
    /// `change_list`; never retry with a new key.
    #[tool(
        annotations(destructive_hint = false, open_world_hint = false),
        input_schema = input::<ChangeProposeArgs>()
    )]
    async fn change_propose(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<Mutation<ChangeResponse>>, CallToolResult> {
        let args: ChangeProposeArgs = decode(raw)?;
        let key = key_for("change_propose", args.idempotency_key);
        let request = ProposeChangeRequest {
            lease_epoch: args.lease_epoch,
            result_sha: args.result_sha,
            branch: args.branch,
        };
        mutation(
            key.clone(),
            self.api.propose_change(args.task_id, &request, &key).await,
        )
    }

    /// Reads a proposed change and its current state.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<ChangeGetArgs>()
    )]
    async fn change_get(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<ChangeResponse>, CallToolResult> {
        let args: ChangeGetArgs = decode(raw)?;
        answer(self.api.get_change(args.change_id).await)
    }

    /// Lists every change proposed for a task, oldest first, including stale
    /// and rejected ones. Use it to find a change whose proposal answer was lost.
    #[tool(
        annotations(read_only_hint = true, open_world_hint = false),
        input_schema = input::<ChangeListArgs>()
    )]
    async fn change_list(
        &self,
        Parameters(raw): Parameters<JsonObject>,
    ) -> Result<Json<ListChangesResponse>, CallToolResult> {
        let args: ChangeListArgs = decode(raw)?;
        answer(self.api.list_changes(args.task_id).await)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for MagentosTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("magentos", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// Decodes a tool's arguments, refusing unknown ones.
fn decode<T: DeserializeOwned>(raw: JsonObject) -> Result<T, CallToolResult> {
    serde_json::from_value(serde_json::Value::Object(raw))
        .map_err(|error| failure(ApiError::validation(format!("invalid arguments: {error}"))))
}

/// The caller's key, or a fresh `mcp-<tool>-<uuid>` for a first attempt.
fn key_for(tool: &str, provided: Option<String>) -> String {
    idempotency_key(provided, &format!("mcp-{tool}"))
}

fn answer<T>(result: Result<T, ApiError>) -> Result<Json<T>, CallToolResult> {
    result.map(Json).map_err(failure)
}

fn mutation<T>(
    idempotency_key: String,
    result: Result<T, ApiError>,
) -> Result<Json<Mutation<T>>, CallToolResult> {
    answer(result.map(|result| Mutation {
        idempotency_key,
        result,
    }))
}

/// A tool error: `isError: true` with the error as structured content.
fn failure(error: ApiError) -> CallToolResult {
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
        MagentosTools::tool_router().list_all()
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

    #[test]
    fn exactly_the_eight_agent_tools_are_listed() {
        let mut names: Vec<_> = tools().into_iter().map(|tool| tool.name).collect();
        names.sort();

        assert_eq!(
            names,
            [
                "change_get",
                "change_list",
                "change_propose",
                "task_claim",
                "task_get",
                "task_list",
                "task_release",
                "task_renew",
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
    fn every_mutation_but_claim_is_fenced_by_task_and_epoch() {
        for name in ["task_renew", "task_release", "change_propose"] {
            let required = required(&tool(name));
            assert!(required.contains(&"task_id".to_owned()), "{name}");
            assert!(required.contains(&"lease_epoch".to_owned()), "{name}");
        }
        let claim = tool("task_claim");
        assert_eq!(required(&claim), ["task_id"], "a claim has no epoch yet");
        assert!(!properties(&claim).contains(&"lease_epoch".to_owned()));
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
    fn schemas_refuse_unknown_arguments_and_describe_outputs() {
        for tool in tools() {
            assert_eq!(
                tool.input_schema.get("additionalProperties"),
                Some(&Value::Bool(false)),
                "{}",
                tool.name
            );
            let output = tool.output_schema.as_ref().expect("an output schema");
            assert_eq!(output["type"], "object", "{}", tool.name);
            assert!(
                tool.description
                    .as_deref()
                    .is_some_and(|text| !text.is_empty()),
                "{}",
                tool.name
            );
        }
        let claim = tool("task_claim");
        let claim_output = claim.output_schema.unwrap();
        let output = claim_output["properties"].as_object().unwrap();
        assert!(output.contains_key("idempotency_key"));
        assert!(output.contains_key("lease_epoch"));
    }
}
