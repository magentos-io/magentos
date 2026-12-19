//! `magentos documents`, `blueprints`, `flows`, `subtasks`, and `features`:
//! versioned documents and what is built on them (see docs/DOCUMENTS.md,
//! docs/FLOWS.md, docs/SUBTASKS.md, docs/FEATURES.md).
//!
//! A document is JSON, or YAML, read from a file. Every write takes
//! `--idempotency-key` to retry safely.

use std::path::{Path, PathBuf};

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{
    AccessScope, AnswerDecisionRequest, AnswerProposalRequest, DocumentKind, DocumentStatus,
    MaterializeFeatureRequest, ProposeDocumentRequest, RepositoryId, RollbackDocumentRequest,
    SaveDocumentRequest, ScopeRef, SetDocumentStatusRequest, SplitTaskRequest, StartFlowRequest,
    SubtaskSpec, validate_save_document, validate_split,
};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Which scope a command is about.
#[derive(ClapArgs, Clone)]
pub(crate) struct ScopeArgs {
    /// deployment (default), organization, project, or repository.
    #[arg(long, default_value = "deployment")]
    scope: String,
    /// The organisation, project, or repository; none for the deployment.
    #[arg(long)]
    id: Option<Uuid>,
}

impl ScopeArgs {
    fn scope_ref(&self) -> Result<ScopeRef, CliError> {
        let scope = AccessScope::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == self.scope)
            .ok_or_else(|| {
                CliError::Context(format!(
                    "--scope {}: expected deployment, organization, project, or repository",
                    self.scope
                ))
            })?;
        let scope_ref = ScopeRef { scope, id: self.id };
        if !scope_ref.is_well_formed() {
            return Err(CliError::Context(
                "--id names the resource of every scope but the deployment".to_owned(),
            ));
        }
        Ok(scope_ref)
    }

    fn query(&self) -> Result<String, CliError> {
        let scope = self.scope_ref()?;
        Ok(match scope.id {
            Some(id) => format!("scope={}&id={id}", scope.scope.as_str()),
            None => format!("scope={}", scope.scope.as_str()),
        })
    }
}

fn kind_of(value: &str) -> Result<DocumentKind, CliError> {
    value.parse::<DocumentKind>().map_err(CliError::from)
}

fn read_document(path: &Path) -> Result<Value, CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| CliError::Context(format!("{}: {error}", path.display())))?;
    serde_json::from_str(&text)
        .or_else(|_| serde_yaml_ng::from_str(&text))
        .map_err(|error| CliError::Context(format!("{}: {error}", path.display())))
}

/// Versioned documents: the duty matrix, flows, limits, blueprints, feature
/// briefs (a person with `io.magentos.document.manage` writes them).
#[derive(Subcommand)]
pub(crate) enum DocumentCommand {
    /// List the documents of a kind that a scope holds.
    List(KindArgs),
    /// Show a document's head.
    Get(NameArgs),
    /// Show the approved documents above and at a scope, widest first.
    Layers(NameArgs),
    /// Save a document from a file as its next revision.
    Save(SaveArgs),
    /// List a document's revisions, newest first.
    History(NameArgs),
    /// Show one revision.
    Show(RevisionArgs),
    /// Show what differs between two revisions.
    Diff(DiffArgs),
    /// Restore a revision as a new revision.
    Rollback(RollbackArgs),
    /// Approve the latest revision.
    Approve(RevisionArgs),
    /// Send the latest revision back to draft.
    Draft(RevisionArgs),
    /// Propose a revision from a file, for a person to accept.
    Propose(ProposeArgs),
    /// List the open proposals of a kind at a scope.
    Proposals(KindArgs),
    /// Accept or reject a proposal.
    Answer(AnswerArgs),
}

/// A kind at a scope.
#[derive(ClapArgs)]
pub(crate) struct KindArgs {
    /// duty_matrix, flow, limits, blueprint, or feature_brief.
    kind: String,
    #[command(flatten)]
    scope: ScopeArgs,
}

/// A document.
#[derive(ClapArgs)]
pub(crate) struct NameArgs {
    /// duty_matrix, flow, limits, blueprint, or feature_brief.
    kind: String,
    /// The document's name; `default` for kinds that have one per scope.
    #[arg(default_value = "default")]
    name: String,
    #[command(flatten)]
    scope: ScopeArgs,
}

/// A save.
#[derive(ClapArgs)]
pub(crate) struct SaveArgs {
    #[command(flatten)]
    document: NameArgs,
    /// The document, as JSON or YAML.
    #[arg(long)]
    file: PathBuf,
    /// The revision you read; a newer one refuses the save.
    #[arg(long)]
    expected_revision: Option<i64>,
    /// Lock it against the scopes below.
    #[arg(long, conflicts_with = "unenforce")]
    enforce: bool,
    /// Remove the lock.
    #[arg(long)]
    unenforce: bool,
    /// Why.
    #[arg(long)]
    reason: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// A revision of a document.
#[derive(ClapArgs)]
pub(crate) struct RevisionArgs {
    #[command(flatten)]
    document: NameArgs,
    /// The revision.
    #[arg(long)]
    revision: i64,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Two revisions.
#[derive(ClapArgs)]
pub(crate) struct DiffArgs {
    #[command(flatten)]
    document: NameArgs,
    /// The older revision.
    #[arg(long)]
    from: i64,
    /// The newer revision.
    #[arg(long)]
    to: i64,
}

/// A rollback.
#[derive(ClapArgs)]
pub(crate) struct RollbackArgs {
    #[command(flatten)]
    revision: RevisionArgs,
}

/// A proposal.
#[derive(ClapArgs)]
pub(crate) struct ProposeArgs {
    #[command(flatten)]
    document: NameArgs,
    /// The proposed document, as JSON or YAML.
    #[arg(long)]
    file: PathBuf,
    /// Why.
    #[arg(long)]
    reason: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// An answer to a proposal.
#[derive(ClapArgs)]
pub(crate) struct AnswerArgs {
    /// The proposal.
    #[arg(long)]
    proposal_id: Uuid,
    /// Reject it instead of accepting.
    #[arg(long)]
    reject: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl DocumentCommand {
    /// Runs one documents command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let http = client.http();
        let response = match self {
            Self::List(args) => {
                let kind = kind_of(&args.kind)?;
                http.get(format!(
                    "{}?{}",
                    client.versioned_endpoint(&format!("documents/{}", kind.as_str()))?,
                    args.scope.query()?
                ))
                .send()
                .await?
            }
            Self::Get(args) => {
                http.get(document_url(client, &args, "", "")?)
                    .send()
                    .await?
            }
            Self::Layers(args) => {
                http.get(document_url(client, &args, "/layers", "")?)
                    .send()
                    .await?
            }
            Self::Save(args) => {
                let kind = kind_of(&args.document.kind)?;
                let request = SaveDocumentRequest {
                    scope: args.document.scope.scope_ref()?,
                    document: read_document(&args.file)?,
                    expected_revision: args.expected_revision,
                    enforced: match (args.enforce, args.unenforce) {
                        (true, _) => Some(true),
                        (_, true) => Some(false),
                        _ => None,
                    },
                    reason: args.reason,
                };
                validate_save_document(&args.document.name, &request)?;
                http.put(client.versioned_endpoint(&format!(
                    "documents/{}/{}",
                    kind.as_str(),
                    args.document.name
                ))?)
                .header(
                    "Idempotency-Key",
                    idempotency_key(args.idempotency_key, "document-save"),
                )
                .json(&request)
                .send()
                .await?
            }
            Self::History(args) => {
                http.get(document_url(client, &args, "/revisions", "")?)
                    .send()
                    .await?
            }
            Self::Show(args) => {
                http.get(document_url(
                    client,
                    &args.document,
                    &format!("/revisions/{}", args.revision),
                    "",
                )?)
                .send()
                .await?
            }
            Self::Diff(args) => {
                http.get(document_url(
                    client,
                    &args.document,
                    "/diff",
                    &format!("&from={}&to={}", args.from, args.to),
                )?)
                .send()
                .await?
            }
            Self::Rollback(args) => {
                let args = args.revision;
                http.post(document_url(client, &args.document, "/rollback", "").map(strip_query)?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "document-rollback"),
                    )
                    .json(&RollbackDocumentRequest {
                        scope: args.document.scope.scope_ref()?,
                        revision: args.revision,
                    })
                    .send()
                    .await?
            }
            Self::Approve(args) => set_status(client, args, DocumentStatus::Approved).await?,
            Self::Draft(args) => set_status(client, args, DocumentStatus::Draft).await?,
            Self::Propose(args) => {
                http.post(document_url(client, &args.document, "/proposals", "").map(strip_query)?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "document-propose"),
                    )
                    .json(&ProposeDocumentRequest {
                        scope: args.document.scope.scope_ref()?,
                        document: read_document(&args.file)?,
                        reason: args.reason,
                    })
                    .send()
                    .await?
            }
            Self::Proposals(args) => {
                let kind = kind_of(&args.kind)?;
                http.get(format!(
                    "{}?{}",
                    client.versioned_endpoint(&format!("documents/{}/proposals", kind.as_str()))?,
                    args.scope.query()?
                ))
                .send()
                .await?
            }
            Self::Answer(args) => {
                http.post(client.versioned_endpoint(&format!(
                    "documents/proposals/{}/answer",
                    args.proposal_id
                ))?)
                .header(
                    "Idempotency-Key",
                    idempotency_key(args.idempotency_key, "document-answer"),
                )
                .json(&AnswerProposalRequest {
                    accept: !args.reject,
                })
                .send()
                .await?
            }
        };
        client.print_response(response).await
    }
}

fn document_url(
    client: &ApiClient,
    args: &NameArgs,
    suffix: &str,
    extra: &str,
) -> Result<String, CliError> {
    let kind = kind_of(&args.kind)?;
    Ok(format!(
        "{}?{}{extra}",
        client.versioned_endpoint(&format!(
            "documents/{}/{}{suffix}",
            kind.as_str(),
            args.name
        ))?,
        args.scope.query()?
    ))
}

/// A POST names its scope in the body, not the query.
fn strip_query(url: String) -> String {
    url.split('?').next().unwrap_or_default().to_owned()
}

async fn set_status(
    client: &ApiClient,
    args: RevisionArgs,
    status: DocumentStatus,
) -> Result<reqwest::Response, CliError> {
    let url = strip_query(document_url(client, &args.document, "/status", "")?);
    Ok(client
        .http()
        .post(url)
        .header(
            "Idempotency-Key",
            idempotency_key(args.idempotency_key, "document-status"),
        )
        .json(&SetDocumentStatusRequest {
            scope: args.document.scope.scope_ref()?,
            status,
            revision: args.revision,
        })
        .send()
        .await?)
}

/// The catalog of documents a deployment starts from.
#[derive(Subcommand)]
pub(crate) enum BlueprintCommand {
    /// List the blueprints.
    List,
    /// Install a blueprint at a scope as a draft document to approve.
    Install(InstallArgs),
}

/// An installation.
#[derive(ClapArgs)]
pub(crate) struct InstallArgs {
    /// flow, duty_matrix, or limits.
    kind: String,
    /// The blueprint's name; it installs under the same name.
    name: String,
    #[command(flatten)]
    scope: ScopeArgs,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl BlueprintCommand {
    /// Runs one blueprints command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List => {
                let response = client
                    .http()
                    .get(client.versioned_endpoint("blueprints")?)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Install(args) => {
                let kind = kind_of(&args.kind)?;
                let list: magentos_contracts::ListBlueprintsResponse = client
                    .http()
                    .get(client.versioned_endpoint("blueprints")?)
                    .send()
                    .await?
                    .error_for_status()?
                    .json()
                    .await?;
                let blueprint = list
                    .blueprints
                    .into_iter()
                    .find(|blueprint| blueprint.kind == kind && blueprint.name == args.name)
                    .ok_or_else(|| {
                        CliError::Context(format!("no {} blueprint named {}", args.kind, args.name))
                    })?;
                let request = SaveDocumentRequest {
                    scope: args.scope.scope_ref()?,
                    document: blueprint.document,
                    expected_revision: None,
                    enforced: None,
                    reason: Some(format!("installed from the `{}` blueprint", blueprint.name)),
                };
                let response = client
                    .http()
                    .put(client.versioned_endpoint(&format!(
                        "documents/{}/{}",
                        kind.as_str(),
                        blueprint.install_as
                    ))?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "blueprint-install"),
                    )
                    .json(&request)
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}

/// Running a flow on a task.
#[derive(Subcommand)]
pub(crate) enum FlowCommand {
    /// Run a flow on a task that is not a subtask.
    Start(FlowStartArgs),
    /// Show a task's flow run.
    Show(TaskArgs),
    /// Approve the step the run waits for.
    Approve(TaskArgs),
}

/// A task.
#[derive(ClapArgs)]
pub(crate) struct TaskArgs {
    /// The task.
    #[arg(long)]
    task_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Starting a flow.
#[derive(ClapArgs)]
pub(crate) struct FlowStartArgs {
    #[command(flatten)]
    task: TaskArgs,
    /// The flow's name, such as `design-plan-build`.
    #[arg(long)]
    flow: String,
}

impl FlowCommand {
    /// Runs one flows command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let response = match self {
            Self::Start(args) => {
                client
                    .http()
                    .post(client.versioned_endpoint(&format!("tasks/{}/flow", args.task.task_id))?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.task.idempotency_key, "flow-start"),
                    )
                    .json(&StartFlowRequest { flow: args.flow })
                    .send()
                    .await?
            }
            Self::Show(args) => {
                client
                    .http()
                    .get(client.versioned_endpoint(&format!("tasks/{}/flow", args.task_id))?)
                    .send()
                    .await?
            }
            Self::Approve(args) => {
                client
                    .http()
                    .post(
                        client
                            .versioned_endpoint(&format!("tasks/{}/flow/approve", args.task_id))?,
                    )
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "flow-approve"),
                    )
                    .send()
                    .await?
            }
        };
        client.print_response(response).await
    }
}

/// Splitting a task into subtasks.
#[derive(Subcommand)]
pub(crate) enum SubtaskCommand {
    /// Split a task into the subtasks of a file, or check it with `--dry-run`.
    Split(SplitArgs),
}

/// A split.
#[derive(ClapArgs)]
pub(crate) struct SplitArgs {
    /// The task to split.
    #[arg(long)]
    task_id: Uuid,
    /// The subtasks, as a JSON or YAML list of `{title, description, priority,
    /// depends_on}`.
    #[arg(long)]
    file: Option<PathBuf>,
    /// One subtask by title; repeat for several. Each waits for none.
    #[arg(long = "title")]
    titles: Vec<String>,
    /// Why.
    #[arg(long)]
    reason: Option<String>,
    /// Check the split against the limits and create nothing.
    #[arg(long)]
    dry_run: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl SubtaskCommand {
    /// Runs one subtasks command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Split(args) => {
                let mut subtasks: Vec<SubtaskSpec> = match &args.file {
                    Some(path) => {
                        serde_json::from_value(read_document(path)?).map_err(|error| {
                            CliError::Context(format!("{}: {error}", path.display()))
                        })?
                    }
                    None => Vec::new(),
                };
                subtasks.extend(args.titles.iter().map(|title| SubtaskSpec {
                    title: title.clone(),
                    description: None,
                    priority: None,
                    depends_on: Vec::new(),
                }));
                let request = SplitTaskRequest {
                    subtasks,
                    reason: args.reason,
                    dry_run: args.dry_run,
                    planning_task_id: None,
                    lease_epoch: None,
                };
                validate_split(&request)?;
                let response = client
                    .http()
                    .post(client.versioned_endpoint(&format!("tasks/{}/split", args.task_id))?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "task-split"),
                    )
                    .json(&request)
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}

/// Feature briefs, from a person's answers to the tasks.
#[derive(Subcommand)]
pub(crate) enum FeatureCommand {
    /// Answer one decision of a brief.
    Answer(FeatureAnswerArgs),
    /// Turn an approved brief into a root task with its subtasks.
    Materialize(MaterializeArgs),
}

/// An answer.
#[derive(ClapArgs)]
pub(crate) struct FeatureAnswerArgs {
    /// The brief's name.
    name: String,
    #[command(flatten)]
    scope: ScopeArgs,
    /// The decision's id.
    #[arg(long)]
    decision: String,
    /// The label of the option chosen.
    #[arg(long)]
    choice: String,
    /// Why.
    #[arg(long)]
    rationale: Option<String>,
    /// The revision you read.
    #[arg(long)]
    expected_revision: i64,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// A materialization.
#[derive(ClapArgs)]
pub(crate) struct MaterializeArgs {
    /// The brief's name.
    name: String,
    #[command(flatten)]
    scope: ScopeArgs,
    /// The repository the tasks are in.
    #[arg(long)]
    repository_id: Uuid,
    /// The revision to materialize: the latest, approved.
    #[arg(long)]
    revision: i64,
    /// The Git baseline of every task.
    #[arg(long)]
    base_sha: String,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl FeatureCommand {
    /// Runs one features command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        let response = match self {
            Self::Answer(args) => {
                client
                    .http()
                    .post(client.versioned_endpoint(&format!("features/{}/answer", args.name))?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "feature-answer"),
                    )
                    .json(&AnswerDecisionRequest {
                        scope: args.scope.scope_ref()?,
                        decision_id: args.decision,
                        choice: args.choice,
                        rationale: args.rationale,
                        expected_revision: args.expected_revision,
                    })
                    .send()
                    .await?
            }
            Self::Materialize(args) => {
                client
                    .http()
                    .post(client.versioned_endpoint("features/materialize")?)
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "feature-materialize"),
                    )
                    .json(&MaterializeFeatureRequest {
                        repository_id: RepositoryId(args.repository_id),
                        scope: args.scope.scope_ref()?,
                        name: args.name,
                        revision: args.revision,
                        base_sha: args.base_sha,
                    })
                    .send()
                    .await?
            }
        };
        client.print_response(response).await
    }
}
