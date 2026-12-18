//! `magentos environments` and `magentos variables` implementations.
//!
//! An environment is a named set of variables and secrets, such as `test`,
//! that a scope defines and its agents may receive (ADR 0017). A variable's
//! value is not secret, so it may be given on the command line.

use std::path::PathBuf;

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{
    EnvironmentName, PutEnvironmentRequest, SecretAccess, SecretExposure, SecretName,
    SetVariableRequest, VariableAccess, validate_put_environment, validate_set_variable,
};
use magentos_ops::Operation;

use super::secrets::{Scope, read_value};
use crate::{client::ApiClient, error::CliError};

/// The environments a scope defines (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List a scope's environments.
    List(ScopeArgs),
    /// Create an environment, or change what agents may do with it.
    Put(PutArgs),
    /// Delete an environment with its variables and secrets.
    Delete(DeleteArgs),
    /// List an environment's revisions, newest first.
    History(NamedArgs),
    /// Show what an environment held at one revision.
    Show(ShowArgs),
    /// List what agents proposed to change in a scope's environments.
    Changes(ChangesArgs),
    /// Apply a change an agent proposed.
    Approve(DecideArgs),
    /// Decline a change an agent proposed.
    Reject(DecideArgs),
    /// Return an environment's settings and variables to a revision, as a new
    /// one. Secrets are not restored: their values live in the vault.
    Rollback(RollbackArgs),
}

/// The variables a scope defines: values that are not secret.
#[derive(Subcommand)]
pub(crate) enum VariableCommand {
    /// List a scope's variables, with their values.
    List(ScopeArgs),
    /// Set a variable.
    Set(SetArgs),
    /// Delete a variable.
    Delete(VariableDeleteArgs),
}

#[derive(ClapArgs)]
pub(crate) struct ScopeArgs {
    #[command(flatten)]
    scope: Scope,
}

/// What agents may do with an environment's variables.
#[derive(Clone, Copy, ValueEnum)]
enum VariablesAccess {
    None,
    Read,
    ReadWrite,
}

/// What agents may do with an environment's secrets.
#[derive(Clone, Copy, ValueEnum)]
enum SecretsAccess {
    None,
    Read,
    /// Agents may propose a value but never receive one.
    Write,
    ReadWrite,
}

#[derive(ClapArgs)]
pub(crate) struct PutArgs {
    /// The environment's name, such as `test`.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// What the environment is for.
    #[arg(long)]
    description: Option<String>,
    /// What agents may do with its variables; a new environment gives none.
    #[arg(long, value_enum)]
    agent_variables: Option<VariablesAccess>,
    /// What agents may do with its secrets; a new environment gives none.
    #[arg(long, value_enum)]
    agent_secrets: Option<SecretsAccess>,
    /// Send its secrets only to runner hosts an operator trusts (the default
    /// for a new environment); `false` also serves untrusted hosts.
    #[arg(long)]
    require_trusted_host: Option<bool>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[derive(ClapArgs)]
pub(crate) struct ChangesArgs {
    #[command(flatten)]
    scope: Scope,
    /// Only the changes still waiting for a decision.
    #[arg(long)]
    pending: bool,
}

#[derive(ClapArgs)]
pub(crate) struct DecideArgs {
    /// The change's identifier.
    change_id: uuid::Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[derive(ClapArgs)]
pub(crate) struct NamedArgs {
    /// The environment's name.
    name: String,
    #[command(flatten)]
    scope: Scope,
}

#[derive(ClapArgs)]
pub(crate) struct ShowArgs {
    /// The environment's name.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// The revision to show.
    #[arg(long)]
    revision: i64,
}

#[derive(ClapArgs)]
pub(crate) struct RollbackArgs {
    /// The environment's name.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// The revision to return to.
    #[arg(long)]
    revision: i64,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[derive(ClapArgs)]
pub(crate) struct DeleteArgs {
    /// The environment's name.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    /// The environment variable it becomes, such as RUST_LOG.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// Put it in a named environment; without one it is part of the scope's
    /// base layer, which every environment includes.
    #[arg(long, value_name = "NAME")]
    environment: Option<String>,
    /// The value.
    #[arg(long, conflicts_with = "value_file")]
    value: Option<String>,
    /// Read the value from this file, or from standard input with `-`.
    #[arg(long, value_name = "PATH")]
    value_file: Option<PathBuf>,
    /// Give it to the checks only, not to the harness (the model).
    #[arg(long)]
    checks_only: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

#[derive(ClapArgs)]
pub(crate) struct VariableDeleteArgs {
    /// The variable's name.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// The environment it is in; absent for the base layer.
    #[arg(long, value_name = "NAME")]
    environment: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one environment operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List(args) => {
                let environments = client.api().list_environments(args.scope.scope()).await?;
                println!("{}", serde_json::to_string(&environments)?);
                Ok(())
            }
            Self::Put(args) => {
                let request = PutEnvironmentRequest {
                    description: args.description,
                    agent_variables: args.agent_variables.map(|access| match access {
                        VariablesAccess::None => VariableAccess::None,
                        VariablesAccess::Read => VariableAccess::Read,
                        VariablesAccess::ReadWrite => VariableAccess::ReadWrite,
                    }),
                    agent_secrets: args.agent_secrets.map(|access| match access {
                        SecretsAccess::None => SecretAccess::None,
                        SecretsAccess::Read => SecretAccess::Read,
                        SecretsAccess::Write => SecretAccess::Write,
                        SecretsAccess::ReadWrite => SecretAccess::ReadWrite,
                    }),
                    require_trusted_host: args.require_trusted_host,
                };
                validate_put_environment(&request)?;
                let operation = Operation::PutEnvironment {
                    scope: args.scope.scope(),
                    name: EnvironmentName::new(args.name)?,
                    request,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Changes(args) => {
                let changes = client
                    .api()
                    .list_environment_changes(args.scope.scope(), args.pending)
                    .await?;
                println!("{}", serde_json::to_string(&changes)?);
                Ok(())
            }
            Self::Approve(args) => {
                let operation = Operation::ApproveEnvironmentChange {
                    change_id: magentos_contracts::EnvironmentChangeId(args.change_id),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Reject(args) => {
                let operation = Operation::RejectEnvironmentChange {
                    change_id: magentos_contracts::EnvironmentChangeId(args.change_id),
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::History(args) => {
                let name = EnvironmentName::new(args.name)?;
                let history = client
                    .api()
                    .environment_history(args.scope.scope(), &name)
                    .await?;
                println!("{}", serde_json::to_string(&history)?);
                Ok(())
            }
            Self::Show(args) => {
                let name = EnvironmentName::new(args.name)?;
                let revision = client
                    .api()
                    .environment_revision(args.scope.scope(), &name, args.revision)
                    .await?;
                println!("{}", serde_json::to_string(&revision)?);
                Ok(())
            }
            Self::Rollback(args) => {
                let operation = Operation::RollbackEnvironment {
                    scope: args.scope.scope(),
                    name: EnvironmentName::new(args.name)?,
                    revision: args.revision,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Delete(args) => {
                let operation = Operation::DeleteEnvironment {
                    scope: args.scope.scope(),
                    name: EnvironmentName::new(args.name)?,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}

impl VariableCommand {
    /// Runs one variable operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List(args) => {
                let variables = client.api().list_variables(args.scope.scope()).await?;
                println!("{}", serde_json::to_string(&variables)?);
                Ok(())
            }
            Self::Set(args) => {
                let value = match (args.value, args.value_file) {
                    (Some(value), _) => value,
                    (None, file) => read_value(file)?,
                };
                let request = SetVariableRequest {
                    value,
                    exposure: if args.checks_only {
                        SecretExposure::Checks
                    } else {
                        SecretExposure::Harness
                    },
                };
                validate_set_variable(&request)?;
                let operation = Operation::SetVariable {
                    scope: args.scope.scope(),
                    environment: args.environment.map(EnvironmentName::new).transpose()?,
                    name: SecretName::new(args.name)?,
                    request,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
            Self::Delete(args) => {
                let operation = Operation::DeleteVariable {
                    scope: args.scope.scope(),
                    environment: args.environment.map(EnvironmentName::new).transpose()?,
                    name: SecretName::new(args.name)?,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}
