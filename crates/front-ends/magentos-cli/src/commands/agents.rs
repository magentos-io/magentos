//! `magentos agents` implementations. These need the operator token.

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{
    AgentCommand, AgentId, CreateAgentRequest, IssueAgentTokenRequest, UpdateAgentRequest,
};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Agent operations for the selected API version.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Register an agent in a project.
    Create(CreateArgs),
    /// Record the harness and model an agent runs on.
    Update(UpdateArgs),
    /// List a project's agents.
    List(ProjectArgs),
    /// Disable an agent; the identity service then stops all of its tokens.
    Disable(AgentArgs),
    /// Ask an agent's runner to finish its task and claim no other.
    Drain(AgentArgs),
    /// Let a drained agent claim tasks again.
    Resume(AgentArgs),
    /// Make an agent ready to work here: find or create it, issue a token
    /// that expires, and write `.env` and `.mcp.json`.
    Enroll(crate::commands::enroll::Args),
    /// Issue, list, and revoke an agent's API tokens, at the identity service.
    #[command(subcommand)]
    Tokens(TokenCommand),
}

/// Token operations.
#[derive(Subcommand)]
pub(crate) enum TokenCommand {
    /// Issue a token. It is printed once and cannot be shown again.
    Issue(IssueArgs),
    /// List an agent's tokens, without their secrets.
    List(AgentIdArgs),
    /// Revoke a token; it stops working from the next request on.
    Revoke(RevokeArgs),
}

impl Command {
    /// Runs one agent operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Create(args) => create(client, args).await,
            Self::Update(args) => update(client, args).await,
            Self::List(args) => list(client, args).await,
            Self::Disable(args) => disable(client, args).await,
            Self::Drain(args) => command(client, args, AgentCommand::Drain).await,
            Self::Resume(args) => command(client, args, AgentCommand::Resume).await,
            Self::Enroll(args) => crate::commands::enroll::run(client, args).await,
            Self::Tokens(TokenCommand::Issue(args)) => issue(client, args).await,
            Self::Tokens(TokenCommand::List(args)) => list_tokens(client, args).await,
            Self::Tokens(TokenCommand::Revoke(args)) => revoke(client, args).await,
        }
    }
}

/// Arguments for registering an agent.
#[derive(ClapArgs)]
pub(crate) struct CreateArgs {
    /// Project the agent works in.
    #[arg(long)]
    project_id: Uuid,
    /// Display name, unique within the project.
    #[arg(long)]
    name: String,
    /// Program that drives the model, such as `codex-cli` or `opencode`.
    #[arg(long)]
    harness: Option<String>,
    /// Model the harness runs, such as `qwen3-coder-30b`.
    #[arg(long)]
    model: Option<String>,
    /// What the agent does in a flow, such as `planner` or `reviewer`;
    /// `developer` when absent.
    #[arg(long)]
    duty: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for changing an agent's profile.
#[derive(ClapArgs)]
pub(crate) struct UpdateArgs {
    /// Agent to update.
    #[arg(long)]
    agent_id: Uuid,
    /// New harness, such as `codex-cli` or `opencode`.
    #[arg(long, conflicts_with = "clear_harness")]
    harness: Option<String>,
    /// Remove the recorded harness.
    #[arg(long)]
    clear_harness: bool,
    /// New model, such as `qwen3-coder-30b`.
    #[arg(long, conflicts_with = "clear_model")]
    model: Option<String>,
    /// Remove the recorded model.
    #[arg(long)]
    clear_model: bool,
    /// New duty, such as `planner`.
    #[arg(long)]
    duty: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments naming a project.
#[derive(ClapArgs)]
pub(crate) struct ProjectArgs {
    /// Project whose agents to list.
    #[arg(long)]
    project_id: Uuid,
}

/// Arguments naming an agent for a mutation.
#[derive(ClapArgs)]
pub(crate) struct AgentArgs {
    /// Agent to act on.
    #[arg(long)]
    agent_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments naming an agent for a read.
#[derive(ClapArgs)]
pub(crate) struct AgentIdArgs {
    /// Agent whose tokens to list.
    #[arg(long)]
    agent_id: Uuid,
}

/// Arguments for issuing a token.
#[derive(ClapArgs)]
pub(crate) struct IssueArgs {
    /// Agent the token authenticates.
    #[arg(long)]
    agent_id: Uuid,
    /// Lifetime in seconds; omit for a token that lasts until revoked.
    #[arg(long)]
    expires_in_seconds: Option<u32>,
    /// Stable key used to safely retry this mutation. A retry returns the
    /// token's metadata but never the token again.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for revoking a token.
#[derive(ClapArgs)]
pub(crate) struct RevokeArgs {
    /// Token to revoke.
    #[arg(long)]
    token_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

async fn create(client: &ApiClient, args: CreateArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("projects/{}/agents", args.project_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "agent-create"),
        )
        .json(&CreateAgentRequest {
            name: args.name,
            harness: args.harness,
            model: args.model,
            duty: args.duty,
        })
        .send()
        .await?;
    client.print_response(response).await
}

/// An absent flag leaves the field alone; `--clear-*` sends `null`.
fn profile_change(value: Option<String>, clear: bool) -> Option<Option<String>> {
    if clear { Some(None) } else { value.map(Some) }
}

async fn update(client: &ApiClient, args: UpdateArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .patch(client.versioned_endpoint(&format!("agents/{}", args.agent_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "agent-update"),
        )
        .json(&UpdateAgentRequest {
            harness: profile_change(args.harness, args.clear_harness),
            model: profile_change(args.model, args.clear_model),
            duty: args.duty,
        })
        .send()
        .await?;
    client.print_response(response).await
}

async fn list(client: &ApiClient, args: ProjectArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.versioned_endpoint(&format!("projects/{}/agents", args.project_id))?)
        .send()
        .await?;
    client.print_response(response).await
}

async fn command(
    client: &ApiClient,
    args: AgentArgs,
    command: AgentCommand,
) -> Result<(), CliError> {
    let name = match command {
        AgentCommand::Drain => "agent-drain",
        AgentCommand::Resume => "agent-resume",
    };
    let operation = Operation::CommandAgent {
        agent_id: AgentId(args.agent_id),
        command,
    };
    let key = idempotency_key(args.idempotency_key, name);
    client.run_operation(operation, Some(key)).await
}

async fn disable(client: &ApiClient, args: AgentArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .post(client.versioned_endpoint(&format!("agents/{}/disable", args.agent_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "agent-disable"),
        )
        .send()
        .await?;
    client.print_response(response).await
}

async fn issue(client: &ApiClient, args: IssueArgs) -> Result<(), CliError> {
    // The typed call waits for the identity service to learn of a new agent.
    let token = client
        .api()
        .issue_agent_token(
            magentos_contracts::AgentId(args.agent_id),
            &IssueAgentTokenRequest {
                expires_in_seconds: args.expires_in_seconds,
            },
            &idempotency_key(args.idempotency_key, "agent-token-issue"),
        )
        .await?;
    println!("{}", serde_json::to_string_pretty(&token)?);
    Ok(())
}

async fn list_tokens(client: &ApiClient, args: AgentIdArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.identity_endpoint(&format!("agents/{}/tokens", args.agent_id))?)
        .send()
        .await?;
    client.print_response(response).await
}

async fn revoke(client: &ApiClient, args: RevokeArgs) -> Result<(), CliError> {
    let response = client
        .http()
        .delete(client.identity_endpoint(&format!("agent-tokens/{}", args.token_id))?)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "agent-token-revoke"),
        )
        .send()
        .await?;
    client.print_response(response).await
}
