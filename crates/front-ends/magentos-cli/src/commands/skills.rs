//! `magentos skills`: the instructions agents receive when they work.
//!
//! A skill starts as a draft, written from a file or imported from a Git
//! repository, and `approve` is what lets agents receive it.

use std::path::PathBuf;

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{
    CreateSkillRequest, ImportSkillRequest, SkillAssignment, SkillScope, UpdateSkillRequest,
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Skills of an organisation (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List an organisation's skills.
    List(OrganizationArgs),
    /// Show one skill, with its text.
    Get(SkillArgs),
    /// Create a draft from a `SKILL.md` file.
    Create(CreateArgs),
    /// Read a draft from a repository, pinned to the commit of a branch.
    Import(ImportArgs),
    /// Replace a skill's text from a file; it becomes a draft again.
    Update(UpdateArgs),
    /// Show what the scan finds in a skill.
    Scan(SkillArgs),
    /// Approve a skill, as it reads now, so agents receive it.
    Approve(SkillArgs),
    /// Give a skill to a project, repository, or agent.
    Assign(AssignArgs),
    /// Take a skill off a project, repository, or agent.
    Unassign(AssignArgs),
    /// Delete a skill.
    Delete(SkillArgs),
}

/// An organisation.
#[derive(ClapArgs)]
pub(crate) struct OrganizationArgs {
    /// The organisation.
    #[arg(long)]
    organization_id: Uuid,
}

/// A skill.
#[derive(ClapArgs)]
pub(crate) struct SkillArgs {
    /// The skill.
    #[arg(long)]
    skill_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for creating a skill.
#[derive(ClapArgs)]
pub(crate) struct CreateArgs {
    #[command(flatten)]
    organization: OrganizationArgs,
    /// The skill's name: lowercase letters, digits, and hyphens.
    #[arg(long)]
    name: String,
    /// Its `SKILL.md`.
    #[arg(long)]
    file: PathBuf,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for importing a skill.
#[derive(ClapArgs)]
pub(crate) struct ImportArgs {
    #[command(flatten)]
    organization: OrganizationArgs,
    /// The connection that reaches the Git host.
    #[arg(long)]
    connection_id: Uuid,
    /// The repository, as `owner/name`.
    #[arg(long)]
    repository: String,
    /// The skill's directory in it; leave out for the root.
    #[arg(long, default_value = "")]
    path: String,
    /// The branch; `main` when left out.
    #[arg(long = "ref")]
    git_ref: Option<String>,
    /// The name to give it; the directory's name when left out.
    #[arg(long)]
    name: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for replacing a skill's text.
#[derive(ClapArgs)]
pub(crate) struct UpdateArgs {
    #[command(flatten)]
    skill: SkillArgs,
    /// Its new `SKILL.md`.
    #[arg(long)]
    file: PathBuf,
}

/// Arguments for assigning a skill.
#[derive(ClapArgs)]
pub(crate) struct AssignArgs {
    #[command(flatten)]
    skill: SkillArgs,
    /// project, repository, or agent.
    #[arg(long)]
    scope: String,
    /// The project, repository, or agent.
    #[arg(long)]
    id: Uuid,
}

impl Command {
    /// Runs one skills command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let http = client.http();
        match self {
            Self::List(args) => {
                let url = client.versioned_endpoint(&format!(
                    "organizations/{}/skills",
                    args.organization_id
                ))?;
                client.print_response(http.get(url).send().await?).await
            }
            Self::Get(args) => {
                let url = client.versioned_endpoint(&format!("skills/{}", args.skill_id))?;
                client.print_response(http.get(url).send().await?).await
            }
            Self::Scan(args) => {
                let url = client.versioned_endpoint(&format!("skills/{}/scan", args.skill_id))?;
                client.print_response(http.get(url).send().await?).await
            }
            Self::Create(args) => {
                let body = read(&args.file)?;
                let url = client.versioned_endpoint(&format!(
                    "organizations/{}/skills",
                    args.organization.organization_id
                ))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "skill-create"),
                    )
                    .json(&CreateSkillRequest {
                        name: args.name,
                        body,
                    })
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Import(args) => {
                let url = client.versioned_endpoint(&format!(
                    "organizations/{}/skills/import",
                    args.organization.organization_id
                ))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "skill-import"),
                    )
                    .json(&ImportSkillRequest {
                        connection_id: magentos_contracts::ConnectionId(args.connection_id),
                        repository: args.repository,
                        path: args.path,
                        git_ref: args.git_ref,
                        name: args.name,
                    })
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Update(args) => {
                let body = read(&args.file)?;
                let url = client.versioned_endpoint(&format!("skills/{}", args.skill.skill_id))?;
                let response = http
                    .put(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.skill.idempotency_key, "skill-update"),
                    )
                    .json(&UpdateSkillRequest { body })
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Approve(args) => {
                // A person approves what they read: read it, then approve that.
                let skill_url = client.versioned_endpoint(&format!("skills/{}", args.skill_id))?;
                let skill: serde_json::Value = http.get(skill_url).send().await?.json().await?;
                let hash = skill["content_hash"].as_str().unwrap_or_default();
                let url =
                    client.versioned_endpoint(&format!("skills/{}/approve", args.skill_id))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "skill-approve"),
                    )
                    .json(&serde_json::json!({ "content_hash": hash }))
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Assign(args) => {
                let assignment = SkillAssignment {
                    scope: scope(&args.scope)?,
                    scope_id: args.id,
                };
                let url = client
                    .versioned_endpoint(&format!("skills/{}/assignments", args.skill.skill_id))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.skill.idempotency_key, "skill-assign"),
                    )
                    .json(&assignment)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Unassign(args) => {
                let scope = scope(&args.scope)?;
                let url = client.versioned_endpoint(&format!(
                    "skills/{}/assignments/{}/{}",
                    args.skill.skill_id,
                    scope.as_str(),
                    args.id
                ))?;
                let response = http
                    .delete(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.skill.idempotency_key, "skill-unassign"),
                    )
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Delete(args) => {
                let url = client.versioned_endpoint(&format!("skills/{}", args.skill_id))?;
                let response = http
                    .delete(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "skill-delete"),
                    )
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}

fn scope(word: &str) -> Result<SkillScope, CliError> {
    serde_json::from_value(serde_json::Value::String(word.to_owned())).map_err(|_| {
        CliError::Context(format!(
            "{word:?} is not a scope: project, repository, or agent"
        ))
    })
}

fn read(path: &std::path::Path) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::Context(format!("{}: {error}", path.display())))
}
