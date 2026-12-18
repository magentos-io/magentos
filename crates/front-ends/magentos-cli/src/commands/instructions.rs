//! `magentos instructions`: the blocks of the system prompt agents always
//! receive.
//!
//! An instruction starts as a draft written from a file, and `approve` is what
//! lets agents receive it. A block of the same name assigned lower down
//! replaces the one above it, unless the organisation's is locked
//! (`assign --scope organization --lock`).

use std::path::PathBuf;

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{
    ApproveInstructionRequest, CreateInstructionRequest, InstructionAssignment, InstructionScope,
    UpdateInstructionRequest, validate_instruction_assignment, validate_instruction_body,
    validate_instruction_description, validate_instruction_name,
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Instructions of an organisation (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List an organisation's instructions.
    List(OrganizationArgs),
    /// Show one instruction, with its text.
    Get(InstructionArgs),
    /// Create a draft from a Markdown file.
    Create(CreateArgs),
    /// Replace an instruction's text from a file; a new text is a draft again.
    Update(UpdateArgs),
    /// Show what the scan finds in an instruction.
    Scan(InstructionArgs),
    /// Approve an instruction, as it reads now, so agents receive it.
    Approve(InstructionArgs),
    /// Give an instruction to the organisation, a project, a repository, or
    /// an agent; `--lock` at the organisation keeps lower blocks of its name out.
    Assign(AssignArgs),
    /// Take an instruction off a node.
    Unassign(NodeArgs),
    /// Show what the tasks of a node receive, and where each block comes from.
    Effective(ScopeArgs),
    /// Delete an instruction.
    Delete(InstructionArgs),
}

/// An organisation.
#[derive(ClapArgs)]
pub(crate) struct OrganizationArgs {
    /// The organisation.
    #[arg(long)]
    organization_id: Uuid,
}

/// An instruction.
#[derive(ClapArgs)]
pub(crate) struct InstructionArgs {
    /// The instruction.
    #[arg(long)]
    instruction_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for creating an instruction.
#[derive(ClapArgs)]
pub(crate) struct CreateArgs {
    #[command(flatten)]
    organization: OrganizationArgs,
    /// The name, the heading of its block: lowercase letters, digits, and hyphens.
    #[arg(long)]
    name: String,
    /// What it is for.
    #[arg(long, default_value = "")]
    description: String,
    /// Its Markdown.
    #[arg(long)]
    file: PathBuf,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for replacing an instruction's text.
#[derive(ClapArgs)]
pub(crate) struct UpdateArgs {
    #[command(flatten)]
    instruction: InstructionArgs,
    /// Its new Markdown.
    #[arg(long)]
    file: PathBuf,
    /// What it is for; empty when left out.
    #[arg(long, default_value = "")]
    description: String,
}

/// A node: organization, project, repository, or agent.
#[derive(ClapArgs)]
pub(crate) struct ScopeArgs {
    /// organization, project, repository, or agent.
    #[arg(long)]
    scope: String,
    /// The organisation, project, repository, or agent.
    #[arg(long)]
    id: Uuid,
}

/// An instruction and a node.
#[derive(ClapArgs)]
pub(crate) struct NodeArgs {
    #[command(flatten)]
    instruction: InstructionArgs,
    #[command(flatten)]
    node: ScopeArgs,
}

/// Arguments for assigning an instruction.
#[derive(ClapArgs)]
pub(crate) struct AssignArgs {
    #[command(flatten)]
    target: NodeArgs,
    /// Lock the name at the organisation: no lower block of it may replace it.
    #[arg(long)]
    lock: bool,
}

impl Command {
    /// Runs one instructions command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let http = client.http();
        match self {
            Self::List(args) => {
                let url = client.versioned_endpoint(&format!(
                    "organizations/{}/instructions",
                    args.organization_id
                ))?;
                client.print_response(http.get(url).send().await?).await
            }
            Self::Get(args) => {
                let url =
                    client.versioned_endpoint(&format!("instructions/{}", args.instruction_id))?;
                client.print_response(http.get(url).send().await?).await
            }
            Self::Scan(args) => {
                let url = client
                    .versioned_endpoint(&format!("instructions/{}/scan", args.instruction_id))?;
                client.print_response(http.get(url).send().await?).await
            }
            Self::Effective(args) => {
                let scope = scope(&args.scope)?;
                let mut url = client.versioned_endpoint("instructions/effective")?;
                url.query_pairs_mut()
                    .append_pair("scope", scope.as_str())
                    .append_pair("scope_id", &args.id.to_string());
                client.print_response(http.get(url).send().await?).await
            }
            Self::Create(args) => {
                let request = CreateInstructionRequest {
                    name: args.name,
                    description: args.description,
                    body: read(&args.file)?,
                };
                validate_instruction_name(&request.name)?;
                validate_instruction_description(&request.description)?;
                validate_instruction_body(&request.body)?;
                let url = client.versioned_endpoint(&format!(
                    "organizations/{}/instructions",
                    args.organization.organization_id
                ))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "instruction-create"),
                    )
                    .json(&request)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Update(args) => {
                let request = UpdateInstructionRequest {
                    description: args.description,
                    body: read(&args.file)?,
                };
                validate_instruction_description(&request.description)?;
                validate_instruction_body(&request.body)?;
                let url = client.versioned_endpoint(&format!(
                    "instructions/{}",
                    args.instruction.instruction_id
                ))?;
                let response = http
                    .put(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.instruction.idempotency_key, "instruction-update"),
                    )
                    .json(&request)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Approve(args) => {
                // A person approves what they read: read it, then approve that.
                let read_url =
                    client.versioned_endpoint(&format!("instructions/{}", args.instruction_id))?;
                let current: serde_json::Value = http.get(read_url).send().await?.json().await?;
                let url = client
                    .versioned_endpoint(&format!("instructions/{}/approve", args.instruction_id))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "instruction-approve"),
                    )
                    .json(&ApproveInstructionRequest {
                        content_hash: current["content_hash"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                    })
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Assign(args) => {
                let assignment = InstructionAssignment {
                    scope: scope(&args.target.node.scope)?,
                    scope_id: args.target.node.id,
                    locked: args.lock,
                };
                validate_instruction_assignment(&assignment)?;
                let url = client.versioned_endpoint(&format!(
                    "instructions/{}/assignments",
                    args.target.instruction.instruction_id
                ))?;
                let response = http
                    .post(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(
                            args.target.instruction.idempotency_key,
                            "instruction-assign",
                        ),
                    )
                    .json(&assignment)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Unassign(args) => {
                let scope = scope(&args.node.scope)?;
                let url = client.versioned_endpoint(&format!(
                    "instructions/{}/assignments/{}/{}",
                    args.instruction.instruction_id,
                    scope.as_str(),
                    args.node.id
                ))?;
                let response = http
                    .delete(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.instruction.idempotency_key, "instruction-unassign"),
                    )
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Delete(args) => {
                let url =
                    client.versioned_endpoint(&format!("instructions/{}", args.instruction_id))?;
                let response = http
                    .delete(url)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "instruction-delete"),
                    )
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}

fn scope(word: &str) -> Result<InstructionScope, CliError> {
    InstructionScope::parse(word).ok_or_else(|| {
        CliError::Context(format!(
            "{word:?} is not a scope: organization, project, repository, or agent"
        ))
    })
}

fn read(path: &std::path::Path) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::Context(format!("{}: {error}", path.display())))
}
