//! `magentos access`: who may do what, where, and how agents ask for more
//! (see docs/CAPABILITIES.md and docs/DELEGATION.md).
//!
//! The rules are the API's. These commands carry arguments and print answers.

use std::collections::BTreeSet;

use clap::{Args as ClapArgs, Subcommand};
use magentos_client::parse_lifetime;
use magentos_contracts::{
    AgentId, CanRequest, CapabilityRequest, DelegationSetting, GrantRequest, GrantSubject,
    ParamValue, Params, RequestAnswer, RequestStatus, Role, ScopeRef, TaskId, UserId,
};
use magentos_ops::Operation;
use uuid::Uuid;

use crate::{client::ApiClient, error::CliError};

/// Capabilities, grants, and agents' requests for them.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// List every capability the deployment offers.
    Capabilities,
    /// Ask whether someone may use a capability, and what decided.
    Can(CanArgs),
    /// List live grants.
    Grants(GrantsArgs),
    /// Grant a capability, or a role's capabilities, to a user or an agent
    /// (needs io.magentos.access.manage; never more than you hold).
    Grant(GrantArgs),
    /// Revoke a grant at once.
    Revoke(RevokeArgs),
    /// List the built-in roles and what each bundles.
    Roles,
    /// Agents' requests for capabilities, and your answers.
    #[command(subcommand)]
    Requests(RequestsCommand),
    /// Ask for a capability this agent lacks (an agent's token).
    Request(RequestArgs),
    /// Whether agents may ask for capabilities, per scope.
    #[command(subcommand)]
    Delegation(DelegationCommand),
}

/// Where something applies: the deployment unless one of these is given.
#[derive(ClapArgs, Clone, Default)]
pub(crate) struct ScopeArgs {
    /// An organisation.
    #[arg(long, conflicts_with_all = ["project", "repository"])]
    organization: Option<Uuid>,
    /// A project.
    #[arg(long, conflicts_with_all = ["organization", "repository"])]
    project: Option<Uuid>,
    /// A repository.
    #[arg(long, alias = "repo", conflicts_with_all = ["organization", "project"])]
    repository: Option<Uuid>,
}

impl ScopeArgs {
    pub(crate) fn scope(&self) -> ScopeRef {
        match (self.organization, self.project, self.repository) {
            (Some(id), _, _) => ScopeRef::organization(id),
            (_, Some(id), _) => ScopeRef::project(id),
            (_, _, Some(id)) => ScopeRef::repository(id),
            _ => ScopeRef::DEPLOYMENT,
        }
    }
}

/// Who a grant is for.
#[derive(ClapArgs, Clone, Default)]
pub(crate) struct SubjectArgs {
    /// A user.
    #[arg(long, conflicts_with = "agent")]
    user: Option<Uuid>,
    /// An agent.
    #[arg(long, conflicts_with = "user")]
    agent: Option<Uuid>,
}

impl SubjectArgs {
    fn subject(&self) -> Option<GrantSubject> {
        match (self.user, self.agent) {
            (Some(id), _) => Some(GrantSubject::User(UserId(id))),
            (_, Some(id)) => Some(GrantSubject::Agent(AgentId(id))),
            _ => None,
        }
    }
}

/// `--limit name=value`, repeated.
#[derive(ClapArgs, Clone, Default)]
pub(crate) struct LimitArgs {
    /// A limit: `hosts=a.org,b.org` (a set), `memory=4096` (a maximum), or
    /// `flag=true`. Repeat for several.
    #[arg(long = "limit", value_name = "NAME=VALUE")]
    limits: Vec<String>,
}

impl LimitArgs {
    fn params(&self) -> Result<Params, CliError> {
        let mut params = Params::none();
        for limit in &self.limits {
            let (name, value) = limit
                .split_once('=')
                .ok_or_else(|| CliError::Context(format!("--limit {limit:?} is not name=value")))?;
            let value = match value {
                "true" => ParamValue::Flag(true),
                "false" => ParamValue::Flag(false),
                number if number.chars().all(|c| c.is_ascii_digit()) && !number.is_empty() => {
                    ParamValue::Max(number.parse().map_err(|_| {
                        CliError::Context(format!("--limit {limit:?} is too large"))
                    })?)
                }
                set => ParamValue::Set(
                    set.split(',')
                        .map(str::trim)
                        .filter(|item| !item.is_empty())
                        .map(str::to_owned)
                        .collect::<BTreeSet<_>>(),
                ),
            };
            params.0.insert(name.to_owned(), value);
        }
        Ok(params)
    }
}

fn ttl_seconds(text: Option<&str>) -> Result<Option<u64>, CliError> {
    text.map(|text| {
        parse_lifetime(text)
            .map(u64::from)
            .map_err(CliError::Context)
    })
    .transpose()
}

/// Arguments for `can`.
#[derive(ClapArgs)]
pub(crate) struct CanArgs {
    /// The capability, such as `io.magentos.exec.network`.
    capability: String,
    #[command(flatten)]
    scope: ScopeArgs,
    #[command(flatten)]
    subject: SubjectArgs,
    #[command(flatten)]
    limits: LimitArgs,
    /// The user subject administers the deployment.
    #[arg(long)]
    admin: bool,
}

/// Arguments for `grants`.
#[derive(ClapArgs)]
pub(crate) struct GrantsArgs {
    #[command(flatten)]
    subject: SubjectArgs,
}

/// Arguments for `grant`.
#[derive(ClapArgs)]
pub(crate) struct GrantArgs {
    /// The capability to grant; or use --role.
    #[arg(required_unless_present = "role")]
    capability: Option<String>,
    /// A built-in role to grant instead: its capabilities, one grant each.
    #[arg(long, conflicts_with = "capability")]
    role: Option<String>,
    #[command(flatten)]
    subject: SubjectArgs,
    #[command(flatten)]
    scope: ScopeArgs,
    #[command(flatten)]
    limits: LimitArgs,
    /// How long it lasts, such as `1h`; required for an agent.
    #[arg(long)]
    ttl: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for `revoke`.
#[derive(ClapArgs)]
pub(crate) struct RevokeArgs {
    /// The grant.
    grant_id: Uuid,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Requests of agents.
#[derive(Subcommand)]
pub(crate) enum RequestsCommand {
    /// List requests, newest first.
    List {
        /// Only pending, approved, denied, or expired ones.
        #[arg(long)]
        status: Option<String>,
    },
    /// Show one request.
    Show { request_id: Uuid },
    /// Approve a request as asked, for the longest the capability allows.
    Approve(AnswerArgs),
    /// Approve a request with narrower limits or a shorter time.
    Narrow(NarrowArgs),
    /// Refuse a request.
    Deny(AnswerArgs),
}

/// Arguments for answering a request.
#[derive(ClapArgs)]
pub(crate) struct AnswerArgs {
    /// The request.
    request_id: Uuid,
    /// How long the grant lasts, such as `30m`.
    #[arg(long)]
    ttl: Option<String>,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Arguments for narrowing an answer.
#[derive(ClapArgs)]
pub(crate) struct NarrowArgs {
    #[command(flatten)]
    answer: AnswerArgs,
    #[command(flatten)]
    limits: LimitArgs,
}

/// Arguments for an agent's request.
#[derive(ClapArgs)]
pub(crate) struct RequestArgs {
    /// The capability wanted.
    capability: String,
    /// Why, in a sentence.
    #[arg(long)]
    reason: String,
    /// The task being worked on.
    #[arg(long)]
    task: Option<Uuid>,
    #[command(flatten)]
    scope: ScopeArgs,
    #[command(flatten)]
    limits: LimitArgs,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

/// Delegation: whether agents may ask.
#[derive(Subcommand)]
pub(crate) enum DelegationCommand {
    /// Whether agents may ask at a scope, and where that is set.
    Show(DelegationScope),
    /// Let agents ask at a scope.
    On(DelegationScope),
    /// Stop agents asking at a scope.
    Off(DelegationScope),
}

/// A scope, and a retry key.
#[derive(ClapArgs)]
pub(crate) struct DelegationScope {
    #[command(flatten)]
    scope: ScopeArgs,
    /// Stable key used to safely retry this mutation.
    #[arg(long)]
    idempotency_key: Option<String>,
}

impl Command {
    /// Runs one access command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Capabilities => print(&client.api().access_capabilities().await?),
            Self::Can(args) => can(client, args).await,
            Self::Grants(args) => print(&client.api().access_grants(args.subject.subject()).await?),
            Self::Grant(args) => grant(client, args).await,
            Self::Revoke(args) => {
                client
                    .run_operation(
                        Operation::RevokeGrant {
                            grant_id: args.grant_id,
                        },
                        args.idempotency_key,
                    )
                    .await
            }
            Self::Roles => {
                for role in Role::ALL {
                    println!("{}: {}", role.as_str(), role.capabilities().join(", "));
                }
                Ok(())
            }
            Self::Requests(command) => command.run(client).await,
            Self::Request(args) => request(client, args).await,
            Self::Delegation(command) => command.run(client).await,
        }
    }
}

fn print<T: serde::Serialize>(value: &T) -> Result<(), CliError> {
    println!("{}", serde_json::to_string(value)?);
    Ok(())
}

async fn can(client: &ApiClient, args: CanArgs) -> Result<(), CliError> {
    let request = CanRequest {
        capability: args.capability,
        params: args.limits.params()?,
        scope: Some(args.scope.scope()),
        subject: args.subject.subject(),
        admin: args.admin,
    };
    print(&client.api().access_can(&request).await?)
}

async fn grant(client: &ApiClient, args: GrantArgs) -> Result<(), CliError> {
    let subject = args
        .subject
        .subject()
        .ok_or_else(|| CliError::Context("name who receives it with --user or --agent".into()))?;
    let scope = args.scope.scope();
    let params = args.limits.params()?;
    let ttl = ttl_seconds(args.ttl.as_deref())?;
    let requests = match (&args.capability, &args.role) {
        (Some(capability), _) => vec![GrantRequest {
            subject,
            capability: capability.clone(),
            params,
            scope,
            ttl_seconds: ttl,
        }],
        (None, Some(role)) => {
            let role = Role::parse(role).ok_or_else(|| {
                CliError::Context(format!(
                    "unknown role {role:?}; see `magentos access roles`"
                ))
            })?;
            role.grants(subject, scope)
                .into_iter()
                .map(|mut request| {
                    request.params = params.clone();
                    request.ttl_seconds = ttl;
                    request
                })
                .collect()
        }
        (None, None) => return Err(CliError::Context("name a capability or --role".into())),
    };
    for (index, request) in requests.into_iter().enumerate() {
        let key = args
            .idempotency_key
            .as_ref()
            .map(|key| format!("{key}-{index}"));
        client
            .run_operation(
                Operation::GrantAccess {
                    request: Box::new(request),
                },
                key,
            )
            .await?;
    }
    Ok(())
}

impl RequestsCommand {
    async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::List { status } => {
                let status = status
                    .map(|name| {
                        RequestStatus::parse(&name).ok_or_else(|| {
                            CliError::Context(format!(
                                "status is pending, approved, denied, or expired, not {name:?}"
                            ))
                        })
                    })
                    .transpose()?;
                print(&client.api().access_requests(status).await?)
            }
            Self::Show { request_id } => print(&client.api().access_request(request_id).await?),
            Self::Approve(args) => {
                let ttl_seconds = ttl_seconds(args.ttl.as_deref())?;
                answer(
                    client,
                    args.request_id,
                    RequestAnswer::Approve { ttl_seconds },
                    args.idempotency_key,
                )
                .await
            }
            Self::Narrow(args) => {
                let ttl_seconds = ttl_seconds(args.answer.ttl.as_deref())?;
                answer(
                    client,
                    args.answer.request_id,
                    RequestAnswer::Narrow {
                        params: args.limits.params()?,
                        ttl_seconds,
                    },
                    args.answer.idempotency_key,
                )
                .await
            }
            Self::Deny(args) => {
                answer(
                    client,
                    args.request_id,
                    RequestAnswer::Deny,
                    args.idempotency_key,
                )
                .await
            }
        }
    }
}

async fn answer(
    client: &ApiClient,
    request_id: Uuid,
    answer: RequestAnswer,
    key: Option<String>,
) -> Result<(), CliError> {
    client
        .run_operation(Operation::AnswerRequest { request_id, answer }, key)
        .await
}

async fn request(client: &ApiClient, args: RequestArgs) -> Result<(), CliError> {
    let scope = args.scope.scope();
    let request = CapabilityRequest {
        capability: args.capability,
        params: args.limits.params()?,
        reason: args.reason,
        task_id: args.task.map(TaskId),
        scope: (scope != ScopeRef::DEPLOYMENT).then_some(scope),
    };
    let key = args
        .idempotency_key
        .unwrap_or_else(|| magentos_client::idempotency_key(None, "cli"));
    print(&client.api().request_capability(&request, &key).await?)
}

impl DelegationCommand {
    async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Show(args) => print(&client.api().delegation(args.scope.scope()).await?),
            Self::On(args) => switch(client, args, true).await,
            Self::Off(args) => switch(client, args, false).await,
        }
    }
}

async fn switch(client: &ApiClient, args: DelegationScope, enabled: bool) -> Result<(), CliError> {
    let setting = DelegationSetting {
        scope: args.scope.scope(),
        enabled,
    };
    client
        .run_operation(Operation::SetDelegation { setting }, args.idempotency_key)
        .await
}
