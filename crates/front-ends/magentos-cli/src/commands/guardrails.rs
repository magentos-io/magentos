//! `magentos guardrails`: the rules enforced on what agents may do.
//!
//! A document is JSON or YAML (see docs/GUARDRAILS.md), read from a file.

use std::{collections::BTreeMap, path::PathBuf};

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{
    CheckStatus, GuardrailActor, GuardrailScope, GuardrailSet, Moment, SimulateGuardrailsRequest,
    ValidateGuardrailsRequest,
};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Guardrails of organisations, projects, and repositories (operator token
/// required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Show a scope's latest guardrails, or an empty set as version 0.
    Get(ScopeArgs),
    /// Set a scope's guardrails from a JSON or YAML file.
    Set(SetArgs),
    /// Check a file with the server and print what is wrong, or odd, in it.
    Validate(ValidateArgs),
    /// Judge a change against the guardrails in force, or a draft file.
    Simulate(SimulateArgs),
}

/// A scope.
#[derive(ClapArgs)]
pub(crate) struct ScopeArgs {
    /// organization, project, or repository.
    #[arg(long)]
    scope: String,
    /// The organisation, project, or repository.
    #[arg(long)]
    id: Uuid,
}

/// Arguments for setting guardrails.
#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// The document, as JSON or YAML.
    #[arg(long)]
    file: PathBuf,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for validating a document.
#[derive(ClapArgs)]
pub(crate) struct ValidateArgs {
    /// The document, as JSON or YAML.
    #[arg(long)]
    file: PathBuf,
}

/// Arguments for a dry run.
#[derive(ClapArgs)]
pub(crate) struct SimulateArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// A draft that stands in for the scope's own guardrails.
    #[arg(long)]
    draft: Option<PathBuf>,
    /// claim, propose, or integrate.
    #[arg(long)]
    moment: String,
    /// The ref the change targets.
    #[arg(long, default_value = "refs/heads/main")]
    target_ref: String,
    /// A path the change touches; repeat for several.
    #[arg(long = "path")]
    paths: Vec<String>,
    /// The lines the change adds and removes.
    #[arg(long, default_value_t = 0)]
    lines_changed: u32,
    /// agent, user, or operator.
    #[arg(long, default_value = "agent")]
    actor: String,
    /// A check and its status as `name=passed|failed|missing`; repeatable.
    #[arg(long = "check")]
    checks: Vec<String>,
}

impl Command {
    /// Runs one guardrails command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Get(args) => {
                let (scope, id) = args.parts()?;
                let response = client
                    .http()
                    .get(
                        client
                            .versioned_endpoint(&format!("guardrails/{}/{id}", scope.as_str()))?,
                    )
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Set(args) => {
                let (scope, id) = args.scope.parts()?;
                let document = GuardrailSet::parse(&read(&args.file)?)?;
                let response = client
                    .http()
                    .put(
                        client
                            .versioned_endpoint(&format!("guardrails/{}/{id}", scope.as_str()))?,
                    )
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "guardrails-set"),
                    )
                    .json(&document)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Validate(args) => {
                let response = client
                    .http()
                    .post(client.versioned_endpoint("guardrails/validate")?)
                    .json(&ValidateGuardrailsRequest {
                        document: read(&args.file)?,
                    })
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Simulate(args) => {
                let (scope, scope_id) = args.scope.parts()?;
                let draft = args
                    .draft
                    .as_deref()
                    .map(|path| read(path).and_then(|text| Ok(GuardrailSet::parse(&text)?)))
                    .transpose()?;
                let mut checks = BTreeMap::new();
                for check in &args.checks {
                    let (name, status) = check.split_once('=').ok_or_else(|| {
                        CliError::Context(format!("--check {check}: expected name=status"))
                    })?;
                    checks.insert(name.to_owned(), word::<CheckStatus>(status)?);
                }
                let response = client
                    .http()
                    .post(client.versioned_endpoint("guardrails/simulate")?)
                    .json(&SimulateGuardrailsRequest {
                        scope,
                        scope_id,
                        draft,
                        moment: word::<Moment>(&args.moment)?,
                        target_ref: args.target_ref,
                        paths: args.paths,
                        lines_changed: args.lines_changed,
                        actor: word::<GuardrailActor>(&args.actor)?,
                        checks,
                    })
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}

impl ScopeArgs {
    fn parts(&self) -> Result<(GuardrailScope, Uuid), CliError> {
        Ok((word::<GuardrailScope>(&self.scope)?, self.id))
    }
}

/// Reads an enum from its snake_case word.
fn word<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, CliError> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| CliError::Context(format!("{value:?} is not a known value here")))
}

fn read(path: &std::path::Path) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::Context(format!("{}: {error}", path.display())))
}
