use clap::{Args, Parser, Subcommand};
use magentos_contracts::{
    AgentId, ClaimTaskRequest, CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest,
    ProjectId, RepositoryId,
};
use reqwest::StatusCode;
use thiserror::Error;
use url::Url;
use uuid::Uuid;

#[derive(Parser)]
#[command(name = "magentos", about = "Magentos development control plane CLI")]
struct Cli {
    #[arg(
        long,
        env = "MAGENTOS_API_URL",
        default_value = "http://localhost:8080"
    )]
    api_url: Url,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Health,
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    Repo {
        #[command(subcommand)]
        command: RepositoryCommand,
    },
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
}

#[derive(Subcommand)]
enum ProjectCommand {
    Create(NameArgs),
}

#[derive(Subcommand)]
enum RepositoryCommand {
    Add(RepositoryArgs),
}

#[derive(Subcommand)]
enum TaskCommand {
    Create(TaskArgs),
    Claim(ClaimTaskArgs),
}

#[derive(Args)]
struct NameArgs {
    #[arg(long)]
    name: String,
}

#[derive(Args)]
struct RepositoryArgs {
    #[arg(long)]
    project_id: Uuid,
    #[arg(long)]
    name: String,
    #[arg(long)]
    git_remote_url: Url,
    #[arg(long, default_value = "refs/heads/main")]
    default_ref: String,
}

#[derive(Args)]
struct TaskArgs {
    #[arg(long)]
    repository_id: Uuid,
    #[arg(long)]
    title: String,
    #[arg(long)]
    base_sha: String,
}

#[derive(Args)]
struct ClaimTaskArgs {
    #[arg(long)]
    task_id: Uuid,
    #[arg(long)]
    agent_id: Uuid,
    #[arg(long, default_value_t = 120)]
    lease_seconds: u32,
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), CliError> {
    let cli = Cli::parse();
    let client = reqwest::Client::new();

    match cli.command {
        Command::Health => {
            let response = client.get(cli.api_url.join("healthz")?).send().await?;
            ensure_success(response).await?;
            println!("healthy");
        }
        Command::Project {
            command: ProjectCommand::Create(args),
        } => {
            let response = client
                .post(cli.api_url.join("v1/projects")?)
                .json(&CreateProjectRequest { name: args.name })
                .send()
                .await?;
            print_response(response).await?;
        }
        Command::Repo {
            command: RepositoryCommand::Add(args),
        } => {
            let response = client
                .post(cli.api_url.join("v1/repositories")?)
                .json(&CreateRepositoryRequest {
                    project_id: ProjectId(args.project_id),
                    name: args.name,
                    git_remote_url: args.git_remote_url,
                    default_ref: Some(args.default_ref),
                })
                .send()
                .await?;
            print_response(response).await?;
        }
        Command::Task {
            command: TaskCommand::Create(args),
        } => {
            let response = client
                .post(cli.api_url.join("v1/tasks")?)
                .json(&CreateTaskRequest {
                    repository_id: RepositoryId(args.repository_id),
                    title: args.title,
                    base_sha: args.base_sha,
                })
                .send()
                .await?;
            print_response(response).await?;
        }
        Command::Task {
            command: TaskCommand::Claim(args),
        } => {
            let idempotency_key = args
                .idempotency_key
                .unwrap_or_else(|| format!("claim-{}", Uuid::new_v4()));
            let response = client
                .post(
                    cli.api_url
                        .join(&format!("v1/tasks/{}/claim", args.task_id))?,
                )
                .header("Idempotency-Key", idempotency_key)
                .json(&ClaimTaskRequest {
                    agent_id: AgentId(args.agent_id),
                    requested_lease_seconds: args.lease_seconds,
                })
                .send()
                .await?;
            print_response(response).await?;
        }
    }

    Ok(())
}

async fn print_response(response: reqwest::Response) -> Result<(), CliError> {
    let response = ensure_success(response).await?;
    println!("{}", response.text().await?);
    Ok(())
}

async fn ensure_success(response: reqwest::Response) -> Result<reqwest::Response, CliError> {
    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let body = response.text().await?;
    Err(CliError::Api { status, body })
}

#[derive(Debug, Error)]
enum CliError {
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Url(#[from] url::ParseError),
    #[error("API request failed with {status}: {body}")]
    Api { status: StatusCode, body: String },
}
