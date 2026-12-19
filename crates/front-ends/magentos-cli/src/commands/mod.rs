//! CLI command registration.

pub(crate) mod access;
pub(crate) mod agents;
pub(crate) mod analytics;
pub(crate) mod auth;
pub(crate) mod changes;
pub(crate) mod connections;
pub(crate) mod dead_letters;
pub(crate) mod delete;
pub(crate) mod documents;
pub(crate) mod enroll;
pub(crate) mod environments;
pub(crate) mod get;
pub(crate) mod git_credential;
pub(crate) mod groups;
pub(crate) mod guardrails;
pub(crate) mod health;
pub(crate) mod init;
pub(crate) mod inspect;
pub(crate) mod instructions;
pub(crate) mod issues;
pub(crate) mod kits;
pub(crate) mod logs;
pub(crate) mod moves;
pub(crate) mod organizations;
pub(crate) mod projects;
pub(crate) mod rename;
pub(crate) mod report;
pub(crate) mod repositories;
pub(crate) mod roles;
#[cfg(feature = "runner")]
pub(crate) mod run;
pub(crate) mod runner_hosts;
pub(crate) mod secrets;
pub(crate) mod service_keys;
pub(crate) mod skills;
pub(crate) mod sync;
pub(crate) mod tags;
pub(crate) mod tasks;
pub(crate) mod tenants;
pub(crate) mod tree;
#[cfg(feature = "tui")]
pub(crate) mod tui;
pub(crate) mod users;
pub(crate) mod verification;

use clap::Subcommand;

use crate::{client::ApiClient, error::CliError};

/// Top-level resource commands.
#[derive(Subcommand)]
pub(crate) enum Command {
    /// Sign in through the deployment's identity provider, in the browser,
    /// with a code on another device (--device), or keep a token
    /// (--with-token).
    Login(auth::LoginArgs),
    /// Sign out: end the session and forget the kept credential.
    Logout(auth::LogoutArgs),
    /// Show how this CLI signs in.
    #[command(subcommand)]
    Auth(auth::AuthCommand),
    /// Check API process liveness.
    Health,
    /// Bind this working copy to a GitHub repository: organisation, project,
    /// connection, and repository, found or created (operator token required).
    Init(init::Args),
    /// List resources or fetch one resource by ID.
    Get(get::Args),
    /// Read a single resource in detail.
    Inspect(inspect::Args),
    /// Delete one resource; use --force to remove or detach its dependents.
    Delete(delete::Args),
    /// Display the ownership context below one resource.
    Tree(tree::Args),
    /// Give a resource a new name (operator token required).
    Rename(rename::Args),
    /// Move a group, project, or repository elsewhere in the catalog
    /// (operator token required).
    #[command(subcommand)]
    Move(moves::Command),
    /// Read or watch the change log of every modification.
    #[command(subcommand)]
    Logs(logs::Command),
    /// Manage provider and Git connections.
    #[command(subcommand)]
    Connections(connections::Command),
    /// Read issues from the external tracker behind a connection.
    #[command(subcommand)]
    Issues(issues::Command),
    /// Manage tenants.
    #[command(subcommand)]
    Tenants(tenants::Command),
    /// Manage organizations.
    #[command(subcommand)]
    Organizations(organizations::Command),
    /// Manage users.
    #[command(subcommand)]
    Users(users::Command),
    /// Manage nested groups and their members.
    #[command(subcommand)]
    Groups(groups::Command),
    /// Define custom roles, and give and take back roles.
    #[command(subcommand)]
    Roles(roles::Command),
    /// Manage projects.
    #[command(subcommand)]
    Projects(projects::Command),
    /// Manage repositories.
    #[command(subcommand)]
    Repositories(repositories::Command),
    /// Manage tasks.
    #[command(subcommand)]
    Tasks(tasks::Command),
    /// Manage agents and their API tokens (operator token required).
    #[command(subcommand)]
    Agents(agents::Command),
    /// Propose and read the changes agents publish for their tasks.
    #[command(subcommand)]
    Changes(changes::Command),
    /// Manage tags on projects, repositories, and tasks.
    #[command(subcommand)]
    Tags(tags::Command),
    /// Manage the secrets of organisations, users, and projects, which the
    /// agents working on their tasks receive (operator token required).
    #[command(subcommand)]
    Secrets(secrets::Command),
    /// Manage the environments of organisations, users, projects, and
    /// repositories: named sets of variables and secrets, such as `test`.
    #[command(subcommand)]
    Environments(environments::Command),
    /// Mirror environments to or from external platforms such as GitHub.
    #[command(subcommand)]
    Sync(sync::Command),
    /// Manage variables, values that are not secret, which agents receive.
    #[command(subcommand)]
    Variables(environments::VariableCommand),
    /// Capabilities, grants, and agents' requests for them.
    #[command(subcommand)]
    Access(access::Command),
    /// Language packs, and what each scope allows of them.
    #[command(subcommand)]
    Kits(kits::Command),
    /// Versioned documents (duty matrix, flows, limits, blueprints, feature
    /// briefs): save, history, diff, rollback, approve, and proposals.
    #[command(subcommand)]
    Documents(documents::DocumentCommand),
    /// The blueprints a deployment starts from, and installing them.
    #[command(subcommand)]
    Blueprints(documents::BlueprintCommand),
    /// Run a flow on a task, and approve its gated steps.
    #[command(subcommand)]
    Flows(documents::FlowCommand),
    /// Split a task into subtasks within the limits.
    #[command(subcommand)]
    Subtasks(documents::SubtaskCommand),
    /// Answer a feature brief's decisions and turn it into tasks.
    #[command(subcommand)]
    Features(documents::FeatureCommand),
    /// Manage the rules enforced on what agents may do: set, validate, and
    /// try them on a change (operator token required).
    #[command(subcommand)]
    Guardrails(guardrails::Command),
    /// How many tests and reviews a change needs.
    #[command(subcommand)]
    Verification(verification::Command),
    /// Manage the skills agents receive: create or import a draft, approve
    /// it, and assign it (operator token required).
    #[command(subcommand)]
    Skills(skills::Command),
    /// Manage the blocks of the system prompt agents always receive: create
    /// a draft, approve it, assign it, and lock its name at the organisation
    /// (operator token required).
    #[command(subcommand)]
    Instructions(instructions::Command),
    /// Manage the keys of background services, such as the worker's
    /// placement planner (operator token required).
    #[command(subcommand)]
    ServiceKeys(service_keys::Command),
    /// The machines `magentos run` works on: what they report, accept, and
    /// are doing (administrators).
    #[command(subcommand)]
    RunnerHosts(runner_hosts::Command),
    /// How often the operator stepped in for each change that landed
    /// (operator token required).
    Report(report::Args),
    /// Metrics by dimensions over time, from the analytics service
    /// (administrators, the operator, and agents for their own project).
    #[command(subcommand)]
    Analytics(analytics::Command),
    /// Deliveries the worker gave up on (operator token required).
    #[command(subcommand)]
    DeadLetters(dead_letters::Command),
    /// Git credential helper for the Magentos Git proxy: prints the agent
    /// token of MAGENTOS_TOKEN or `.env` (configured by `agents enroll`).
    GitCredential(git_credential::Args),
    /// Open the operator console (operator token required).
    #[cfg(feature = "tui")]
    Tui,
    /// Start coding-agent harnesses on this working copy's tasks, one per
    /// enrolled agent; each agent's own token is used.
    #[cfg(feature = "runner")]
    Run(run::Args),
}

impl Command {
    /// Whether the command sends the kept credential. Health checks need
    /// none, and the Git credential helper prints the agent token only.
    pub(crate) fn uses_kept_credential(&self) -> bool {
        !matches!(self, Self::Health | Self::GitCredential(_))
    }

    /// Runs one top-level command.
    pub(crate) async fn run(self, client: &ApiClient) -> Result<(), CliError> {
        match self {
            Self::Login(_) | Self::Logout(_) | Self::Auth(_) => Err(CliError::Context(
                "signing in and out runs before a client is built".to_owned(),
            )),
            Self::Health => health::run(client).await,
            Self::Init(args) => init::run(client, args).await,
            Self::Get(args) => get::run(client, args).await,
            Self::Inspect(args) => inspect::run(client, args).await,
            Self::Delete(args) => delete::run(client, args).await,
            Self::Tree(args) => tree::run(client, args).await,
            Self::Rename(args) => rename::run(client, args).await,
            Self::Move(command) => command.run(client).await,
            Self::Logs(command) => command.run(client).await,
            Self::Connections(command) => command.run(client).await,
            Self::Issues(command) => command.run(client).await,
            Self::Tenants(command) => command.run(client).await,
            Self::Organizations(command) => command.run(client).await,
            Self::Users(command) => command.run(client).await,
            Self::Groups(command) => command.run(client).await,
            Self::Roles(command) => command.run(client).await,
            Self::Projects(command) => command.run(client).await,
            Self::Repositories(command) => command.run(client).await,
            Self::Tasks(command) => command.run(client).await,
            Self::Agents(command) => command.run(client).await,
            Self::Changes(command) => command.run(client).await,
            Self::Tags(command) => command.run(client).await,
            Self::Secrets(command) => command.run(client).await,
            Self::Environments(command) => command.run(client).await,
            Self::Variables(command) => command.run(client).await,
            Self::Sync(command) => command.run(client).await,
            Self::Access(command) => command.run(client).await,
            Self::Kits(command) => command.run(client).await,
            Self::Skills(command) => command.run(client).await,
            Self::Instructions(command) => command.run(client).await,
            Self::Guardrails(command) => command.run(client).await,
            Self::Documents(command) => command.run(client).await,
            Self::Blueprints(command) => command.run(client).await,
            Self::Flows(command) => command.run(client).await,
            Self::Subtasks(command) => command.run(client).await,
            Self::Features(command) => command.run(client).await,
            Self::Verification(command) => command.run(client).await,
            Self::ServiceKeys(command) => command.run(client).await,
            Self::RunnerHosts(command) => command.run(client).await,
            Self::Report(args) => report::run(client, args).await,
            Self::Analytics(command) => command.run(client).await,
            Self::DeadLetters(command) => command.run(client).await,
            Self::GitCredential(args) => git_credential::run(args),
            #[cfg(feature = "tui")]
            Self::Tui => tui::run(client).await,
            #[cfg(feature = "runner")]
            Self::Run(args) => run::run(args).await,
        }
    }
}
