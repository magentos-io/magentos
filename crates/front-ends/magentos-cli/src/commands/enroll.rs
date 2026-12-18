//! `magentos agents enroll`: an agent ready to work in this working copy, in
//! one command, or a numbered pool of them for `magentos run`. It composes
//! existing routes and needs the operator token.

use std::path::{Path, PathBuf};

use clap::Args as ClapArgs;
use magentos_contracts::{
    AgentResponse, CreateAgentRequest, IssueAgentTokenRequest, ProjectId, RepositoryId,
    UpdateAgentRequest, validate_create_agent,
};
use url::Url;
use uuid::Uuid;

use crate::{
    client::{ApiClient, derived_key, idempotency_key, parse_lifetime},
    error::CliError,
    workspace::{
        AGENTS_DIR, AgentFile, IGNORED_DIRS, ProjectFile, TOKEN_VARIABLE, configure_git_remote,
        ensure_git_ignored, is_tracked, set_env_variable, write_mcp_config,
    },
};

/// Lifetime of an enrolment token unless `--ttl` says otherwise: one working day.
const DEFAULT_TTL: &str = "8h";
/// The remote `enroll` points at the Magentos Git proxy.
const PROXY_REMOTE: &str = "magentos";

/// Arguments for enrolling an agent.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Agent name, unique within the project, such as `claude-1`. An agent
    /// of that name is reused; otherwise it is created. With `--count`, the
    /// prefix of the numbered names.
    name: String,
    /// Enrol `<name>-1` to `<name>-N` for `magentos run`, leaving `.env` and
    /// `.mcp.json` alone.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=32))]
    count: Option<u32>,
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
    /// What the agent does in a flow, such as `planner`; `developer` when
    /// absent. A duty given to an agent that exists changes it.
    #[arg(long)]
    duty: Option<String>,
    /// How long the token works, such as `8h`, `30m`, or `2d`.
    #[arg(long, default_value = DEFAULT_TTL, value_parser = parse_lifetime)]
    ttl: u32,
    /// Repository whose Git proxy remote, `magentos`, is added to the working
    /// copy; defaults to the one `magentos init` recorded.
    #[arg(long)]
    repository_id: Option<Uuid>,
    /// Working copy to write the agent files, `.env`, and `.mcp.json` into.
    #[arg(long, default_value = ".")]
    dir: PathBuf,
}

/// Finds or creates the agents, issues each a token that expires, and writes
/// the files the runner and a harness need.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let project_file = ProjectFile::read(&args.dir)?;
    let repository_id = args
        .repository_id
        .map(RepositoryId)
        .or_else(|| project_file.as_ref().map(|file| file.repository_id));
    let project_id = match args.project_id {
        Some(id) => ProjectId(id),
        None => project_file.map(|file| file.project_id).ok_or_else(|| {
            CliError::Context(
                "no project: pass --project-id or run `magentos init` first".to_owned(),
            )
        })?,
    };
    let names = match args.count {
        None => vec![args.name],
        Some(count) => (1..=count).map(|n| format!("{}-{n}", args.name)).collect(),
    };
    let requests = names
        .into_iter()
        .map(|name| CreateAgentRequest {
            name,
            harness: args.harness.clone(),
            model: args.model.clone(),
            duty: args.duty.clone(),
        })
        .collect::<Vec<_>>();
    for request in &requests {
        validate_create_agent(request)?;
    }
    // A single agent is also the one a harness started by hand uses, through
    // `.env` and `.mcp.json`; a pool of agents is for `magentos run` only.
    let manual = args.count.is_none();
    // Checked before a token exists: ignoring a tracked file does not stop
    // Git from committing it, so the token would leave with the next push.
    for file in [".env", AGENTS_DIR] {
        if (file != ".env" || manual) && is_tracked(&args.dir, file) {
            return Err(CliError::Context(format!(
                "{file} is tracked by Git, so a token would be committed; run \
                 `git rm -r --cached {file}`, commit that, then enroll again"
            )));
        }
    }
    // Ignored before a token lands in them, so a failed write cannot leave a
    // secret in a file Git would pick up.
    let mut ignored = Vec::new();
    for entry in IGNORED_DIRS.into_iter().chain(manual.then_some(".env")) {
        if ensure_git_ignored(&args.dir, entry)? {
            ignored.push(entry);
        }
    }
    let api = client.api();
    let api_url = api.base_url().clone();

    for request in requests {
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

        println!("Agent {} ({}) is enrolled.", agent.name, agent.id.0);
        if let Some(expires_at) = token.expires_at {
            println!("Its token {}… works until {expires_at}.", token.prefix);
        }
        if AgentFile::path(&args.dir, &agent.name).is_some() {
            let file = AgentFile {
                api_url: api_url.clone(),
                agent_id: agent.id,
                name: agent.name.clone(),
                harness: agent.harness.clone(),
                model: agent.model.clone(),
                token: secret.clone(),
                token_expires_at: token.expires_at.map(|at| at.to_rfc3339()),
            };
            let path = file.write(&args.dir)?;
            println!("Wrote it to {} for `magentos run`.", path.display());
        } else {
            println!(
                "Its name is not a plain file name (letters, digits, `.`, `_`, `-`), \
                 so `magentos run` cannot start it."
            );
        }
        if manual {
            write_manual_files(&args.dir, &api_url, &secret)?;
        }
    }
    for entry in ignored {
        println!("Added {entry} to .gitignore.");
    }
    if let Some(repository_id) = repository_id {
        add_proxy_remote(&args.dir, &api.git_remote_url(repository_id), manual)?;
    }
    Ok(())
}

/// Adds the `magentos` remote, the repository through the Git proxy. A
/// harness started by hand gets the token from `magentos git-credential`;
/// `magentos run` passes each session's token itself.
fn add_proxy_remote(dir: &Path, url: &Url, manual: bool) -> Result<(), CliError> {
    let helper = manual.then(credential_helper);
    if !configure_git_remote(dir, PROXY_REMOTE, url, helper.as_deref())? {
        return Ok(());
    }
    println!(
        "Remote {PROXY_REMOTE} is {url}: push the task branch there, without GitHub credentials."
    );
    if manual {
        println!(
            "Git reads the token through `magentos git-credential`; none is written to .git/config."
        );
    }
    Ok(())
}

/// The helper Git runs: this very binary, so it works without `magentos` on
/// the `PATH`.
fn credential_helper() -> String {
    let program = std::env::current_exe()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| "magentos".to_owned());
    format!("!\"{program}\" git-credential")
}

/// Writes the token to `.env` and the MCP configuration to `.mcp.json`, for a
/// harness started by hand.
fn write_manual_files(dir: &Path, api_url: &Url, secret: &str) -> Result<(), CliError> {
    let env_file = dir.join(".env");
    set_env_variable(&env_file, TOKEN_VARIABLE, secret)?;
    set_env_variable(
        &env_file,
        "MAGENTOS_API_URL",
        api_url.as_str().trim_end_matches('/'),
    )?;
    let mcp = write_mcp_config(dir, api_url)?;

    println!("Wrote {TOKEN_VARIABLE} to {}.", env_file.display());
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
    let duty_changed = request
        .duty
        .as_ref()
        .is_some_and(|duty| *duty != agent.duty);
    if !changed(&request.harness, &agent.harness)
        && !changed(&request.model, &agent.model)
        && !duty_changed
    {
        return Ok(agent);
    }
    let update = UpdateAgentRequest {
        harness: request.harness.map(Some),
        model: request.model.map(Some),
        duty: request.duty,
    };
    Ok(api
        .update_agent(
            agent.id,
            &update,
            &idempotency_key(None, "agent-enroll-update"),
        )
        .await?)
}
