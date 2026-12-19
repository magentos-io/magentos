//! `magentos secrets` implementations.
//!
//! A value is read from a file or standard input, never from the command
//! line, where shell history and process listings would keep it.

use std::{
    fs,
    io::{self, IsTerminal, Read},
    path::PathBuf,
};

use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use magentos_contracts::{
    EnvironmentName, OrganizationId, ProjectId, RepositoryId, SecretExposure, SecretName,
    SecretScope, SetSecretRequest, UserId, validate_set_secret,
};
use magentos_ops::{Operation, SecretValue};
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Secrets of organisations, users, projects, and repositories, which the
/// agents working on their tasks receive (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List a scope's secrets, without their values.
    List(Scope),
    /// Set a secret's value, read from a file or standard input.
    Set(SetArgs),
    /// Delete a secret and every version of its value.
    Delete(DeleteArgs),
}

impl Command {
    /// Runs one secret operation.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List(scope) => {
                let secrets = client.api().list_secrets(scope.scope()).await?;
                println!("{}", serde_json::to_string(&secrets)?);
                Ok(())
            }
            Self::Set(args) => set(client, args).await,
            Self::Delete(args) => {
                let operation = Operation::DeleteSecret {
                    scope: args.scope.scope(),
                    environment: args.environment.map(EnvironmentName::new).transpose()?,
                    name: SecretName::new(args.name)?,
                };
                client.run_operation(operation, args.idempotency_key).await
            }
        }
    }
}

/// The organisation, user, project, or repository that owns the secret.
#[derive(ClapArgs)]
#[group(required = true, multiple = false)]
pub(crate) struct Scope {
    /// An organisation's secret, shared by its projects.
    #[arg(long, value_name = "ID")]
    organization: Option<Uuid>,
    /// A user's secret, shared by the projects the user owns.
    #[arg(long, value_name = "ID")]
    user: Option<Uuid>,
    /// A project's secret; it wins over its owner's of the same name.
    #[arg(long, value_name = "ID")]
    project: Option<Uuid>,
    /// A repository's secret; it wins over its project's of the same name.
    #[arg(long, value_name = "ID")]
    repository: Option<Uuid>,
}

impl Scope {
    pub(crate) fn scope(&self) -> SecretScope {
        match (self.organization, self.user, self.project, self.repository) {
            (Some(id), ..) => SecretScope::Organization(OrganizationId(id)),
            (_, Some(id), ..) => SecretScope::Owner(UserId(id)),
            (_, _, Some(id), _) => SecretScope::Project(ProjectId(id)),
            (_, _, _, Some(id)) => SecretScope::Repository(RepositoryId(id)),
            // clap requires exactly one of them.
            (None, None, None, None) => unreachable!("clap requires a scope"),
        }
    }
}

/// How far a secret may reach on the runner.
#[derive(Clone, Copy, Default, ValueEnum)]
enum Exposure {
    /// Only the checks of `.magentos.toml` see it.
    #[default]
    Checks,
    /// The harness, and so the model, sees it too.
    Harness,
}

/// Arguments for setting a secret.
#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    /// The environment variable it becomes, such as TEST_DATABASE_URL.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// Who sees it on the runner. The checks run code the model wrote, so
    /// give runners test credentials only.
    #[arg(long, value_enum, default_value_t)]
    exposure: Exposure,
    /// Read the value from this file, or from standard input with `-` (the
    /// default). One trailing line break is dropped.
    #[arg(long, value_name = "PATH")]
    value_file: Option<PathBuf>,
    /// Put it in a named environment, such as `test`; without one it is part
    /// of the scope's base layer, which every environment includes.
    #[arg(long, value_name = "NAME")]
    environment: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for deleting a secret.
#[derive(ClapArgs)]
pub(crate) struct DeleteArgs {
    /// The secret's name.
    name: String,
    #[command(flatten)]
    scope: Scope,
    /// The environment the secret is in; absent for the base layer.
    #[arg(long, value_name = "NAME")]
    environment: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

async fn set(client: &ApiClient, args: SetArgs) -> Result<(), CliError> {
    let name = SecretName::new(args.name)?;
    let value = read_value(args.value_file)?;
    let exposure = match args.exposure {
        Exposure::Checks => SecretExposure::Checks,
        Exposure::Harness => SecretExposure::Harness,
    };
    validate_set_secret(&SetSecretRequest {
        value: value.clone(),
        exposure,
    })?;
    let operation = Operation::SetSecret {
        scope: args.scope.scope(),
        environment: args.environment.map(EnvironmentName::new).transpose()?,
        name,
        value: SecretValue::new(value),
        exposure,
    };
    client.run_operation(operation, args.idempotency_key).await
}

pub(crate) fn read_value(path: Option<PathBuf>) -> Result<String, CliError> {
    let mut value = match path {
        Some(path) if path.as_os_str() != "-" => fs::read_to_string(&path)?,
        _ => {
            let mut stdin = io::stdin();
            if stdin.is_terminal() {
                eprintln!("Type the value, then press Ctrl-D on a new line:");
            }
            let mut value = String::new();
            stdin.read_to_string(&mut value)?;
            value
        }
    };
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::read_value;

    #[test]
    fn a_value_file_loses_one_trailing_line_break_only() {
        let dir = std::env::temp_dir().join(format!("magentos-secret-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("value");
        for (written, read) in [
            ("plain", "plain"),
            ("line\n", "line"),
            ("crlf\r\n", "crlf"),
            ("pem\n\n", "pem\n"),
        ] {
            std::fs::File::create(&path)
                .unwrap()
                .write_all(written.as_bytes())
                .unwrap();
            assert_eq!(read_value(Some(path.clone())).unwrap(), read, "{written:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
