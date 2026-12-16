//! `magentos verification`: how many tests and reviews a change needs, per
//! organisation, project, or repository (see docs/VERIFICATION.md).

use clap::{Args as ClapArgs, Subcommand};
use magentos_contracts::{GuardrailScope, VerificationSettings};
use uuid::Uuid;

use crate::{
    client::{ApiClient, idempotency_key},
    error::CliError,
};

/// Verification settings (operator token required).
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Show a scope's latest settings, or the defaults as version 0.
    Get(ScopeArgs),
    /// Show the settings in force for a scope, once wider scopes apply.
    Effective(ScopeArgs),
    /// Set a scope's settings; a lower scope can only tighten what it inherits.
    Set(SetArgs),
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

/// Arguments for setting the settings.
#[derive(ClapArgs)]
pub(crate) struct SetArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// Agent reviewers to ask for.
    #[arg(long, default_value_t = 0)]
    agent_reviewers: u8,
    /// Approving reviews needed, agents and operators together.
    #[arg(long, default_value_t = 1)]
    quorum: u8,
    /// Of those, how many must be operators.
    #[arg(long, default_value_t = 1)]
    human_approvals: u8,
    /// Ask for a passing test.
    #[arg(long)]
    tests: bool,
    /// Require the test to run in a container.
    #[arg(long)]
    container_required: bool,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one verification command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Get(args) => {
                let (scope, id) = args.parts()?;
                let response = client
                    .http()
                    .get(
                        client
                            .versioned_endpoint(&format!("verification/{}/{id}", scope.as_str()))?,
                    )
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Effective(args) => {
                let (scope, id) = args.parts()?;
                let response = client
                    .http()
                    .get(client.versioned_endpoint(&format!(
                        "verification/{}/{id}/effective",
                        scope.as_str()
                    ))?)
                    .send()
                    .await?;
                client.print_response(response).await
            }
            Self::Set(args) => {
                let (scope, id) = args.scope.parts()?;
                let settings = VerificationSettings {
                    agent_reviewers: args.agent_reviewers,
                    quorum: args.quorum,
                    human_approvals: args.human_approvals,
                    tests: args.tests,
                    container_required: args.container_required,
                };
                let response = client
                    .http()
                    .put(
                        client
                            .versioned_endpoint(&format!("verification/{}/{id}", scope.as_str()))?,
                    )
                    .header(
                        "Idempotency-Key",
                        idempotency_key(args.idempotency_key, "verification-set"),
                    )
                    .json(&settings)
                    .send()
                    .await?;
                client.print_response(response).await
            }
        }
    }
}

impl ScopeArgs {
    fn parts(&self) -> Result<(GuardrailScope, Uuid), CliError> {
        let scope = serde_json::from_value(serde_json::Value::String(self.scope.clone()))
            .map_err(|_| CliError::Context(format!("{:?} is not a scope", self.scope)))?;
        Ok((scope, self.id))
    }
}
