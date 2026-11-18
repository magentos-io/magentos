//! `magentos agents enroll`: an agent ready to work in this working copy, in
//! one command. It composes existing routes and needs the operator token.

use std::path::PathBuf;

use clap::Args as ClapArgs;
use magentos_contracts::{
    AgentResponse, CreateAgentRequest, IssueAgentTokenRequest, ProjectId, UpdateAgentRequest,
    validate_create_agent,
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, derived_key, idempotency_key, parse_lifetime},
    error::CliError,
    workspace::{
        ProjectFile, TOKEN_VARIABLE, ensure_git_ignored, is_tracked, set_env_variable,
        write_mcp_config,
    },
};

/// Lifetime of an enrolment token unless `--ttl` says otherwise: one working day.
const DEFAULT_TTL: &str = "8h";

/// Arguments for enrolling an agent.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Agent name, unique within the project, such as `claude-1`. An agent
    /// of that name is reused; otherwise it is created.
    name: String,
    /// Project the agent works in; defaults to the one `magentos init`
    /// recorded in `.magentos/project.json`.
    #[arg(long)]
    project_id: Option<Uuid>,
    /// Program that drives the model, such as `claude-code` or `opencode`.
    #[arg(long)]
    harness: Option<String>,
    /// Model the harness runs, such as `qwen3-coder-30b`.
    #[arg(long)]
    model: Option<String>,
    /// How long the token works, such as `8h`, `30m`, or `2d`.
    #[arg(long, default_value = DEFAULT_TTL, value_parser = parse_lifetime)]
    ttl: u32,
    /// Working copy to write `.env` and `.mcp.json` into.
    #[arg(long, default_value = ".")]
    dir: PathBuf,
}

/// Finds or creates the agent, issues it a token that expires, and writes the
/// files a harness needs.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let project_id = match args.project_id {
        Some(id) => ProjectId(id),
        None => ProjectFile::read(&args.dir)?
            .map(|file| file.project_id)
            .ok_or_else(|| {
                CliError::Context(
                    "no project: pass --project-id or run `magentos init` first".to_owned(),
                )
            })?,
    };
    let request = CreateAgentRequest {
        name: args.name,
        harness: args.harness,
        model: args.model,
    };
    validate_create_agent(&request)?;
    // Checked before a token exists: ignoring a tracked file does not stop
    // Git from committing it, so the token would leave with the next push.
    if is_tracked(&args.dir, ".env") {
        return Err(CliError::Context(
            ".env is tracked by Git, so the token would be committed; run              `git rm --cached .env`, commit that, then enroll again"
                .to_owned(),
        ));
    }
    let api = client.api();

    let agent = agent(client, project_id, request).await?;
    let token = api
        .issue_agent_token(
            agent.id,
            &IssueAgentTokenRequest {
                expires_in_seconds: Some(args.ttl),
            },
            // A fresh key: a replay would not carry the secret again.
            &idempotency_key(None, "agent-enroll-token"),
        )
        .await?;
    let secret = token.token.ok_or_else(|| {
        CliError::Context("the API returned the token without its secret".to_owned())
    })?;

    let api_url = api.base_url().clone();
    let env_file = args.dir.join(".env");
    // Ignored before the token lands in it, so a failed write cannot leave
    // the secret in a file Git would pick up.
    let ignored = ensure_git_ignored(&args.dir, ".env")?;
    set_env_variable(&env_file, TOKEN_VARIABLE, &secret)?;
    set_env_variable(
        &env_file,
        "MAGENTOS_API_URL",
        api_url.as_str().trim_end_matches('/'),
    )?;
    let mcp = write_mcp_config(&args.dir, &api_url)?;

    println!("Agent {} ({}) is enrolled.", agent.name, agent.id.0);
    if let Some(expires_at) = token.expires_at {
        println!("Its token {}… works until {expires_at}.", token.prefix);
    }
    println!("Wrote {TOKEN_VARIABLE} to {}.", env_file.display());
    if ignored {
        println!("Added .env to .gitignore.");
    }
    println!(
        "Wrote the magentos server to {}; it reads ${{{TOKEN_VARIABLE}}}, so it can be committed.",
        mcp.display()
    );
    // Harnesses expand `${MAGENTOS_TOKEN}` from their own environment; few
    // read `.env` themselves.
    println!(
        "Load {} into the harness's environment before starting it, such as `set -a; . ./.env; set +a`.",
        env_file.display()
    );
    Ok(())
}

/// The project's agent of that name, its profile brought up to date; or a
/// new one, created under a key derived from the project and the name.
async fn agent(
    client: &ApiClient,
    project_id: ProjectId,
    request: CreateAgentRequest,
) -> Result<AgentResponse, CliError> {
    let api = client.api();
    let existing = api
        .list_agents(project_id)
        .await?
        .agents
        .into_iter()
        .find(|agent| agent.name == request.name);
    let Some(agent) = existing else {
        let key = derived_key("agent-enroll", &[&project_id.0.to_string(), &request.name]);
        return Ok(api.create_agent(project_id, &request, &key).await?);
    };
    if agent.disabled_at.is_some() {
        return Err(CliError::Context(format!(
            "agent {} is disabled; enroll another name",
            agent.name
        )));
    }
    let changed =
        |wanted: &Option<String>, current: &Option<String>| wanted.is_some() && wanted != current;
    if !changed(&request.harness, &agent.harness) && !changed(&request.model, &agent.model) {
        return Ok(agent);
    }
    let update = UpdateAgentRequest {
        harness: request.harness.map(Some),
        model: request.model.map(Some),
    };
    Ok(api
        .update_agent(
            agent.id,
            &update,
            &idempotency_key(None, "agent-enroll-update"),
        )
        .await?)
}
