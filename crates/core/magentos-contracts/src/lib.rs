//! Versioned request, response, identifier, and validation contracts shared by
//! Magentos transports and application services.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;
use uuid::Uuid;

mod access;
mod accounts;
mod agents;
mod analytics;
mod attempts;
mod authorization;
mod capabilities;
mod catalog;
mod change_log;
mod changes;
mod code;
mod dependencies;
mod discussions;
mod duties;
mod environments;
mod events;
mod flows;
mod groups;
mod guardrails;
mod instructions;
mod kits;
mod oauth;
mod operations;
mod packs;
mod parcel;
mod placement;
mod runner_hosts;
mod secrets;
mod service_keys;
mod session;
mod shell;
mod sign_in;
mod signals;
mod skills;
mod splits;
mod sync;
mod tags;
mod task_events;
mod tasks;
mod tracker;
mod verification;
mod versioning;

pub use access::*;
pub use accounts::*;
pub use agents::*;
pub use analytics::*;
pub use attempts::*;
pub use authorization::*;
pub use capabilities::*;
pub use catalog::*;
pub use change_log::*;
pub use changes::*;
pub use code::*;
pub use dependencies::*;
pub use discussions::*;
pub use duties::*;
pub use environments::*;
pub use events::*;
pub use flows::*;
pub use groups::*;
pub use guardrails::*;
pub use instructions::*;
pub use kits::*;
pub use oauth::*;
pub use operations::*;
pub use packs::*;
pub use parcel::*;
pub use placement::*;
pub use runner_hosts::*;
pub use secrets::*;
pub use service_keys::*;
pub use session::*;
pub use shell::*;
pub use sign_in::*;
pub use signals::*;
pub use skills::*;
pub use splits::*;
pub use sync::*;
pub use tags::*;
pub use task_events::*;
pub use tasks::*;
pub use tracker::{
    CreateTrackerIssueRequest, DEFAULT_TRACKER_PAGE_SIZE, GetTrackerIssueQuery,
    ListTrackerIssuesQuery, MAX_TRACKER_CURSOR_LENGTH, MAX_TRACKER_DESCRIPTION_LENGTH,
    MAX_TRACKER_PAGE_SIZE, MAX_TRACKER_REFERENCE_LENGTH, MAX_TRACKER_TITLE_LENGTH, NewTrackerIssue,
    TrackerContainer, TrackerContainerKind, TrackerIssue, TrackerPage, TrackerPageRequest,
    TrackerState, validate_create_tracker_issue, validate_new_tracker_issue,
    validate_tracker_external_id, validate_tracker_page, validate_tracker_target,
};
pub use verification::*;
pub use versioning::*;

macro_rules! id_type {
    ($name:ident) => {
        #[doc = concat!("Opaque identifier for a ", stringify!($name), " resource.")]
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
        #[serde(transparent)]
        #[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
        #[cfg_attr(test, derive(ts_rs::TS), ts(export))]
        pub struct $name(pub Uuid);
    };
}

id_type!(ProjectId);
id_type!(RepositoryId);
id_type!(TaskId);
id_type!(AgentId);
id_type!(AgentTokenId);
id_type!(ConnectedSessionId);
id_type!(ServiceKeyId);
id_type!(TenantId);
id_type!(OrganizationId);
id_type!(UserId);
id_type!(ConnectionId);
id_type!(GroupId);
id_type!(ChangeId);
id_type!(ProposalId);
id_type!(EnvironmentChangeId);
id_type!(SyncLinkId);
id_type!(RoleBindingId);
id_type!(RoleId);

/// Public resource kinds supported by destructive and context operations.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ResourceKind {
    /// Organizations.
    Organization,
    /// Users.
    User,
    /// Projects.
    Project,
    /// Repositories.
    Repository,
    /// Connections.
    Connection,
    /// Tasks.
    Task,
    /// Groups.
    Group,
    /// Agents.
    Agent,
}

impl ResourceKind {
    /// Returns the plural HTTP path component for the resource.
    pub fn path(self) -> &'static str {
        match self {
            Self::Organization => "organizations",
            Self::User => "users",
            Self::Project => "projects",
            Self::Repository => "repositories",
            Self::Connection => "connections",
            Self::Task => "tasks",
            Self::Group => "groups",
            Self::Agent => "agents",
        }
    }

    /// Returns the singular audit aggregate type.
    pub fn aggregate_type(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::User => "user",
            Self::Project => "project",
            Self::Repository => "repository",
            Self::Connection => "connection",
            Self::Task => "task",
            Self::Group => "group",
            Self::Agent => "agent",
        }
    }
}

/// Outcome of deleting a resource.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeleteResourceResponse {
    /// Deleted resource kind.
    pub resource: ResourceKind,
    /// Deleted stable resource identity.
    pub id: Uuid,
    /// Whether dependent records were removed or detached.
    pub forced: bool,
}

/// A context-oriented node in a resource hierarchy.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ResourceTreeNode {
    /// Resource represented by this node.
    pub resource: ResourceKind,
    /// Stable resource identity.
    pub id: Uuid,
    /// Human-readable name or task title.
    pub name: String,
    /// Descendants in ownership context order.
    pub children: Vec<Self>,
}

/// Context hierarchy rooted at a public resource.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ResourceTreeResponse {
    /// Requested resource and all of its owned context.
    pub root: ResourceTreeNode,
}

/// Start of every Magentos resource name: the `mrn` scheme and the
/// `io.magentos` namespace.
pub const MRN_PREFIX: &str = "mrn:io.magentos:";

/// Stable public Magentos resource name, `mrn:io.magentos:{resource}:{uuid}`.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Mrn(String);

impl Mrn {
    /// Builds the canonical MRN for a resource with a UUID identity.
    pub fn new(resource: &'static str, id: Uuid) -> Self {
        Self(format!("{MRN_PREFIX}{resource}:{id}"))
    }

    /// Returns the canonical string representation.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Request for creating a tenant: a customer of the deployment, which holds
/// organisations.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateTenantRequest {
    /// Short name for addresses: lower-case letters, digits, and dashes.
    pub slug: String,
    /// Human-readable tenant name.
    pub name: String,
}

/// Persisted tenant returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TenantResponse {
    /// Internal stable identifier.
    pub id: TenantId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Short name for addresses.
    pub slug: String,
    /// Human-readable tenant name.
    pub name: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Tenants matching a listing, oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListTenantsResponse {
    /// The tenants.
    pub tenants: Vec<TenantResponse>,
}

/// Verifies a new tenant's slug and name.
pub fn validate_create_tenant(request: &CreateTenantRequest) -> Result<(), ValidationError> {
    validate_required("name", &request.name)?;
    validate_required("slug", &request.slug)?;
    let mut characters = request.slug.chars();
    let first_ok = characters
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit());
    if !first_ok
        || !characters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || request.slug.len() > 63
    {
        return Err(ValidationError::InvalidAccess(
            "a tenant's slug is lower-case letters, digits, and dashes, at most 63".into(),
        ));
    }
    Ok(())
}

/// Request for creating an organization.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateOrganizationRequest {
    /// Human-readable organization name.
    pub name: String,
}

/// Persisted organization returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct OrganizationResponse {
    /// Internal stable identifier.
    pub id: OrganizationId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Human-readable organization name.
    pub name: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Filters for listing organizations.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListOrganizationsQuery {
    /// Maximum number of organizations to return.
    pub limit: Option<u32>,
}

/// Organizations matching a [`ListOrganizationsQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListOrganizationsResponse {
    /// Matching organizations.
    pub organizations: Vec<OrganizationResponse>,
}

/// A user as the control plane knows it: a copy of an account of the
/// identity service (see [`AccountResponse`]), which creates and changes
/// users.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UserResponse {
    /// Internal stable identifier.
    pub id: UserId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// The account's display name.
    pub name: String,
    /// The account's email, when it has one.
    #[serde(default)]
    pub email: Option<String>,
    /// When the account was created.
    pub created_at: DateTime<Utc>,
    /// When the account was disabled.
    #[serde(default)]
    pub disabled_at: Option<DateTime<Utc>>,
}

/// Filters for listing users.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListUsersQuery {
    /// Maximum number of users to return.
    pub limit: Option<u32>,
}

/// Users matching a [`ListUsersQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListUsersResponse {
    /// Matching users.
    pub users: Vec<UserResponse>,
}

/// Exactly one principal that owns a project.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(tag = "owner_type", content = "owner_id", rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ProjectOwner {
    /// An organization owns the project.
    Organization(OrganizationId),
    /// A user owns the project.
    User(UserId),
}

/// Stable provider kind resolved through the connection provider registry.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(transparent)]
pub struct ConnectionProvider(String);

impl ConnectionProvider {
    /// Validates and builds a provider kind.
    pub fn new(value: impl Into<String>) -> Result<Self, ValidationError> {
        let value = value.into();
        let valid = !value.is_empty()
            && value.len() <= 63
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !valid {
            return Err(ValidationError::InvalidConnectionProvider);
        }
        Ok(Self(value))
    }

    /// Returns the registry lookup key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Credential type used by a provider connection.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum ConnectionAuthMethod {
    /// Provider OAuth access and refresh tokens.
    OAuth,
    /// A provider personal access token.
    PersonalAccessToken,
    /// Public generic Git access without a secret.
    Public,
    /// A generic Git HTTPS credential.
    HttpsToken,
    /// A generic Git SSH private key.
    SshKey,
}

/// Principal that owns a reusable provider connection.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "owner_type", content = "owner_id", rename_all = "snake_case")]
pub enum ConnectionOwner {
    /// A user owns the connection.
    User(UserId),
    /// An organization owns the connection.
    Organization(OrganizationId),
    /// A project owns the connection.
    Project(ProjectId),
}

/// Request for registering a connection and its encrypted credential material.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateConnectionRequest {
    /// Principal that owns the connection.
    pub owner: ConnectionOwner,
    /// Provider used by the connection.
    pub provider: ConnectionProvider,
    /// Credential method used by the provider.
    pub auth_method: ConnectionAuthMethod,
    /// Human-readable connection name, unique within its owner.
    pub name: String,
    /// Provider-specific non-secret settings validated by the provider adapter.
    #[serde(default)]
    pub provider_config: serde_json::Value,
    /// Secret credential material. Public connections omit this field.
    pub credential: Option<String>,
}

/// Persisted connection returned by the API without credential material.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ConnectionResponse {
    /// Internal stable identifier.
    pub id: ConnectionId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Principal that owns the connection.
    pub owner: ConnectionOwner,
    /// Provider used by the connection.
    pub provider: ConnectionProvider,
    /// Credential method used by the provider.
    pub auth_method: ConnectionAuthMethod,
    /// Provider-specific non-secret settings.
    pub provider_config: serde_json::Value,
    /// Human-readable connection name.
    pub name: String,
    /// Lifecycle status.
    pub status: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Filters for listing connections.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListConnectionsQuery {
    /// Restrict to a user owner.
    pub user_id: Option<UserId>,
    /// Restrict to an organization owner.
    pub organization_id: Option<OrganizationId>,
    /// Restrict to a project owner.
    pub project_id: Option<ProjectId>,
    /// Restrict to a provider kind.
    pub provider: Option<String>,
    /// Restrict to a lifecycle status.
    pub status: Option<String>,
    /// Maximum number of connections to return.
    pub limit: Option<u32>,
}

/// Connections matching a [`ListConnectionsQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListConnectionsResponse {
    /// Matching connections. Credential material is never returned.
    pub connections: Vec<ConnectionResponse>,
}

/// Request to begin a browser-based OAuth connection.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct StartOAuthConnectionRequest {
    /// Principal that will own the resulting connection.
    pub owner: ConnectionOwner,
    /// Registered provider that handles the OAuth flow.
    pub provider: ConnectionProvider,
    /// Human-readable connection name.
    pub name: String,
    /// Provider-specific, non-secret connection settings.
    #[serde(default)]
    pub provider_config: serde_json::Value,
    /// Which client receives the redirect; the command line when absent.
    #[serde(default)]
    pub client: OAuthClient,
}

/// Authorization URL generated by the API for a pending OAuth connection.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct StartOAuthConnectionResponse {
    /// URL that the caller must open in the user's browser.
    pub authorization_url: Url,
}

/// Callback values captured by the local OAuth listener.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CompleteOAuthConnectionRequest {
    /// Single-use authorization state returned by the provider.
    pub state: String,
    /// Authorization code returned by the provider.
    pub code: String,
}

/// Validates whether a credential is present for the selected method.
pub fn validate_connection_credential(
    auth_method: ConnectionAuthMethod,
    credential: Option<&str>,
) -> Result<(), ValidationError> {
    match (auth_method, credential) {
        (ConnectionAuthMethod::Public, None) => Ok(()),
        (ConnectionAuthMethod::Public, Some(_)) => Err(ValidationError::UnexpectedCredential),
        (_, Some(value)) if value.trim().is_empty() => Err(ValidationError::Required("credential")),
        // A private key is multi-line text and keeps its final line break.
        (ConnectionAuthMethod::SshKey, Some(_)) => Ok(()),
        // A token is a single word. One that carries a line break, usually added
        // by a shell piping it in, cannot be sent as an HTTP header and would
        // fail every later call in a confusing way.
        (_, Some(value)) if value.chars().any(|c| c.is_whitespace() || c.is_control()) => {
            Err(ValidationError::CredentialNotAToken)
        }
        (_, Some(_)) => Ok(()),
        (_, None) => Err(ValidationError::Required("credential")),
    }
}

/// Request for creating a project that owns repositories and policies.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateProjectRequest {
    /// Human-readable project name.
    pub name: String,
    /// Principal that exclusively owns the project.
    pub owner: ProjectOwner,
}

/// Lease cap of a project that never set one, in seconds.
pub const DEFAULT_MAX_LEASE_SECONDS: u32 = 300;
/// Shortest lease cap a project may set, in seconds.
pub const MIN_MAX_LEASE_SECONDS: u32 = 60;
/// Longest lease cap a project may set, in seconds.
pub const MAX_MAX_LEASE_SECONDS: u32 = 1800;

fn default_max_lease_seconds() -> u32 {
    DEFAULT_MAX_LEASE_SECONDS
}

/// Persisted project returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ProjectResponse {
    /// Stable project identifier.
    pub id: ProjectId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Human-readable project name.
    pub name: String,
    /// Principal that owns the project. Projects created before ownership was
    /// introduced have no recorded owner.
    pub owner: Option<ProjectOwner>,
    /// Longest lease, in seconds, an agent of the project may hold at once.
    #[serde(default = "default_max_lease_seconds")]
    pub max_lease_seconds: u32,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Request for renaming a project or changing its lease cap. Omitted fields
/// stay as they are; at least one must be present.
///
/// Only the operator may send it. A lease already granted keeps its expiry;
/// the new cap applies to the next claim or renewal.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateProjectRequest {
    /// New name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New lease cap in seconds, from 60 to 1800.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lease_seconds: Option<u32>,
}

/// Verifies a project update: at least one field, each valid.
pub fn validate_update_project(request: &UpdateProjectRequest) -> Result<(), ValidationError> {
    if let Some(name) = &request.name {
        validate_name(name)?;
    }
    if let Some(seconds) = request.max_lease_seconds {
        validate_max_lease_seconds(seconds)?;
    }
    if request.name.is_none() && request.max_lease_seconds.is_none() {
        return Err(ValidationError::Required("name or max_lease_seconds"));
    }
    Ok(())
}

/// Verifies that a lease cap is within the range a project may set.
pub fn validate_max_lease_seconds(seconds: u32) -> Result<(), ValidationError> {
    if !(MIN_MAX_LEASE_SECONDS..=MAX_MAX_LEASE_SECONDS).contains(&seconds) {
        return Err(ValidationError::InvalidMaxLeaseSeconds);
    }

    Ok(())
}

/// Filters for listing projects.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListProjectsQuery {
    /// Restrict to projects owned by this organization.
    pub organization_id: Option<OrganizationId>,
    /// Restrict to projects owned by this user.
    pub user_id: Option<UserId>,
    /// Restrict to projects carrying a `key` or `key=value` tag.
    pub tag: Option<String>,
    /// Maximum number of projects to return.
    pub limit: Option<u32>,
}

/// Projects matching a [`ListProjectsQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListProjectsResponse {
    /// Matching projects.
    pub projects: Vec<ProjectResponse>,
}

/// Request for registering a Git repository in a project.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateRepositoryRequest {
    /// Project that owns the repository.
    pub project_id: ProjectId,
    /// Repository display name, unique within its project.
    pub name: String,
    /// Clone or fetch URL for the Git remote.
    pub git_remote_url: Url,
    /// Protected ref used as the default integration target.
    pub default_ref: Option<String>,
    /// Optional permitted connection used for authenticated Git access.
    pub connection_id: Option<ConnectionId>,
}

/// Persisted repository returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RepositoryResponse {
    /// Stable repository identifier.
    pub id: RepositoryId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Project that owns the repository.
    pub project_id: ProjectId,
    /// Repository display name.
    pub name: String,
    /// Configured Git remote URL.
    pub git_remote_url: Url,
    /// Default target ref for future integrations.
    pub default_ref: String,
    /// Optional connection used for authenticated Git access.
    pub connection_id: Option<ConnectionId>,
    /// Approvals a change needs before the worker merges it.
    #[serde(default = "default_required_approvals")]
    pub required_approvals: u32,
    /// How the worker merges a change's pull request: `merge`, `squash`, or
    /// `rebase`.
    #[serde(default = "default_merge_method")]
    pub merge_method: String,
    /// The environment its tasks run with unless a task names one; `None`
    /// gives agents only the base layers.
    #[serde(default)]
    pub agent_environment: Option<EnvironmentName>,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Where a repository's default ref points on its Git host, read when asked:
/// the base a new task starts from.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RepositoryHeadResponse {
    /// Repository read.
    pub repository_id: RepositoryId,
    /// The repository's default ref.
    #[serde(rename = "ref")]
    pub git_ref: String,
    /// Commit the ref pointed to when it was read.
    pub sha: String,
    /// Connection the host was read through; its tracker lists the issues.
    pub connection_id: ConnectionId,
    /// The host's name for the repository, such as `acme/app`.
    pub target: String,
}

/// Approvals a repository requires unless the operator set another number.
pub const DEFAULT_REQUIRED_APPROVALS: u32 = 1;
/// Most approvals a repository may require.
pub const MAX_REQUIRED_APPROVALS: u32 = 10;
/// Ways the worker may merge a pull request.
pub const MERGE_METHODS: [&str; 3] = ["merge", "squash", "rebase"];

fn default_required_approvals() -> u32 {
    DEFAULT_REQUIRED_APPROVALS
}

fn default_merge_method() -> String {
    MERGE_METHODS[0].to_owned()
}

/// Request for renaming a repository, or changing its remote, default ref,
/// or integration policy. Omitted fields stay as they are; at least one must
/// be present. The new policy applies to the next decision the worker makes,
/// including for changes already open.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRepositoryRequest {
    /// New name, unique within the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New Git remote URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_remote_url: Option<Url>,
    /// New default ref, such as `main` or `refs/heads/main`; stored in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_ref: Option<String>,
    /// Approvals a change needs before the worker merges it, from 0 to 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_approvals: Option<u32>,
    /// `merge`, `squash`, or `rebase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_method: Option<String>,
    /// The environment the repository's tasks run with unless a task names
    /// one (ADR 0017); an empty string clears it, leaving only the base layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_environment: Option<String>,
}

/// Verifies a repository policy update.
pub fn validate_update_repository(
    request: &UpdateRepositoryRequest,
) -> Result<(), ValidationError> {
    if request
        .required_approvals
        .is_some_and(|approvals| approvals > MAX_REQUIRED_APPROVALS)
    {
        return Err(ValidationError::InvalidRequiredApprovals);
    }
    if request
        .merge_method
        .as_deref()
        .is_some_and(|method| !MERGE_METHODS.contains(&method))
    {
        return Err(ValidationError::InvalidMergeMethod);
    }
    if let Some(environment) = request.agent_environment.as_deref()
        && !environment.is_empty()
    {
        EnvironmentName::new(environment)?;
    }
    if let Some(name) = &request.name {
        validate_name(name)?;
    }
    if let Some(default_ref) = &request.default_ref {
        validate_branch_name(
            default_ref
                .strip_prefix("refs/heads/")
                .unwrap_or(default_ref),
        )?;
    }
    if request.required_approvals.is_none()
        && request.merge_method.is_none()
        && request.name.is_none()
        && request.git_remote_url.is_none()
        && request.default_ref.is_none()
        && request.agent_environment.is_none()
    {
        return Err(ValidationError::Required(
            "name, git_remote_url, default_ref, required_approvals, merge_method, or agent_environment",
        ));
    }
    Ok(())
}

/// Filters for listing repositories.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListRepositoriesQuery {
    /// Restrict to one project.
    pub project_id: Option<ProjectId>,
    /// Restrict to repositories carrying a `key` or `key=value` tag.
    pub tag: Option<String>,
    /// Maximum number of repositories to return.
    pub limit: Option<u32>,
}

/// Repositories matching a [`ListRepositoriesQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListRepositoriesResponse {
    /// Matching repositories.
    pub repositories: Vec<RepositoryResponse>,
}

/// Request for changing the connection a repository uses for Git access.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetRepositoryConnectionRequest {
    /// Connection to use from now on, or `null` to detach the repository from
    /// any connection. The field is required, so an empty body cannot detach
    /// a repository by accident.
    #[serde(deserialize_with = "required_nullable")]
    pub connection_id: Option<ConnectionId>,
}

/// Deserializes a field that must be present but may be `null`.
///
/// Serde treats a missing `Option` field as `None` unless a custom
/// deserializer is set, so this one exists to make the field mandatory.
fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

/// Request for creating a task from a fixed Git object.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateTaskRequest {
    /// Repository containing the task's source baseline.
    pub repository_id: RepositoryId,
    /// Concise work description.
    pub title: String,
    /// SHA-1 or SHA-256 Git object ID used as the immutable baseline.
    pub base_sha: String,
    /// What to do, in full: the agent reads it with the task. Empty when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Urgency from -100 to 100; higher is more urgent. 0 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
    /// Optional ticket in an external tracker that this task mirrors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_link: Option<TaskExternalLinkRequest>,
    /// The agent that takes the task, when a person asks one agent for it:
    /// only that agent may claim it, and it is told at once. An enabled agent
    /// of the repository's project. Anyone may take it when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_agent_id: Option<AgentId>,
    /// What the task asks of its agent. A discussion needs `assigned_agent_id`
    /// and no `external_link`. `work` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
    /// The environment the task runs with (ADR 0017), instead of its
    /// repository's. Agents receive only the base layers when neither names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentName>,
    /// The task this one is a subtask of. It must be in the same repository,
    /// the parent must still be open, and the tree may go at most
    /// [`MAX_SUBTASK_DEPTH`] levels deep. A parent that has open subtasks is
    /// not claimable and completes when its subtasks do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_task_id: Option<TaskId>,
}

/// Request-side link between a task and a ticket in an external tracker.
///
/// The connection must be usable by the repository's project, under the same
/// direct-ownership rule that governs repository connections.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskExternalLinkRequest {
    /// Connection used to reach the tracker.
    pub connection_id: ConnectionId,
    /// Ticket identifier in the tracker.
    pub external_id: String,
    /// Optional human-facing ticket URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<Url>,
}

/// Persisted tracker link returned with a task.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskExternalLinkResponse {
    /// Provider kind of the connection that reaches the tracker.
    pub provider: String,
    /// Connection used to reach the tracker.
    pub connection_id: ConnectionId,
    /// Ticket identifier in the tracker.
    pub external_id: String,
    /// Optional human-facing ticket URL.
    pub url: Option<String>,
}

/// Persisted task returned by the API.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskResponse {
    /// Stable task identifier.
    pub id: TaskId,
    /// Public resource name of the task.
    pub mrn: Mrn,
    /// Repository containing the task's baseline.
    pub repository_id: RepositoryId,
    /// Concise work description.
    pub title: String,
    /// What to do; empty when the task has only a title. Complete when the task
    /// is read, created, or edited alone; a task list carries its first
    /// [`TASK_LIST_DESCRIPTION_LENGTH`] characters, the last one `…` when cut.
    #[serde(default)]
    pub description: String,
    /// Urgency from -100 to 100; higher is more urgent.
    #[serde(default)]
    pub priority: i32,
    /// Immutable Git baseline for the task.
    pub base_sha: String,
    /// Current task lifecycle state.
    pub status: String,
    /// Optimistic-concurrency version.
    pub version: i64,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Claims made so far; each claim uses one attempt.
    #[serde(default)]
    pub attempts: u32,
    /// Claims allowed before the task fails for good.
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    /// The only agent that may claim the task, when one was named; absent
    /// when any agent may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub assigned_agent_id: Option<AgentId>,
    /// What the task asks of its agent: `discussion` tasks are worked
    /// read-only and end in a proposed ticket, not a change.
    #[serde(default)]
    pub kind: TaskKind,
    /// The task this one is a subtask of, when it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub parent_task_id: Option<TaskId>,
}

/// Attempts a task allows unless created with another limit; also what an
/// outcome stored before the field existed reads as.
fn default_max_attempts() -> u32 {
    3
}

/// Request for acquiring a time-limited task lease.
///
/// The claimant is the authenticated agent, never a field of the request:
/// unknown fields such as a leftover `agent_id` are refused.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimTaskRequest {
    /// Requested lease duration, clamped to the project's cap. Omitted, it
    /// asks for the cap itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_lease_seconds: Option<u32>,
}

/// Request for claiming the next eligible task of the agent's project.
///
/// The server picks the task: highest priority, then oldest, among the tasks
/// whose prerequisites are completed, that have attempts left, and whose
/// requirements (`io.magentos.task.requires.*` tags) the agent and its
/// runner host meet, capacity in use on the host included.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NextTaskRequest {
    /// Requested lease duration, clamped to the project's cap. Omitted, it
    /// asks for the cap itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_lease_seconds: Option<u32>,
    /// Only consider the tasks of this repository, such as the one a runner
    /// has checked out: a claim spends one of the task's attempts, so a caller
    /// that cannot work on other repositories should never claim their tasks.
    /// Omitted, every repository of the agent's project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<RepositoryId>,
    /// Only consider the tasks of repositories the Git proxy can serve: those
    /// with a connection and an HTTP remote. A runner, which clones through
    /// the proxy, asks for this so it never claims a task it cannot clone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub proxied_repositories_only: bool,
}

/// Outcome of asking for the next task.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct NextTaskResponse {
    /// The task now leased to the agent, or `null` when no task is eligible:
    /// wait, then ask again.
    pub claimed: Option<ClaimedTask>,
}

/// A task claimed by `tasks/next`: its lease and everything needed to work on
/// it.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct ClaimedTask {
    /// The lease granted, with the `lease_epoch` every later call needs.
    pub lease: ClaimTaskResponse,
    /// The task, its repository, and the history of its earlier attempts.
    pub task: TaskDetailResponse,
    /// The loop this attempt runs, pinned at the claim. Absent from servers
    /// that predate loops: the runner then runs the standard one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_loop: Option<LoopPin>,
}

/// Lease result returned after a successful or idempotently replayed claim or
/// renewal.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct ClaimTaskResponse {
    /// Claimed task.
    pub task_id: TaskId,
    /// Resulting task lifecycle state.
    pub status: String,
    /// Monotonic fencing token required by future protected operations.
    pub lease_epoch: i64,
    /// Database-authoritative expiry time.
    pub expires_at: DateTime<Utc>,
    /// Longest lease the project allows, in seconds, when this one was granted.
    #[serde(default = "default_max_lease_seconds")]
    pub max_lease_seconds: u32,
    /// When to renew: the last third of the granted duration begins here. Absent
    /// from outcomes stored before the field existed.
    #[serde(default)]
    pub renew_before: Option<DateTime<Utc>>,
}

/// The instant at which a lease that expires at `expires_at`, granted for
/// `granted_seconds`, should be renewed: one third of the duration before expiry.
///
/// It is the instruction a slow model can follow without doing arithmetic.
pub fn renew_before(expires_at: DateTime<Utc>, granted_seconds: u32) -> DateTime<Utc> {
    expires_at - chrono::Duration::seconds(i64::from(granted_seconds / 3))
}

/// Repository facts a runner or client needs to reach a task's source.
///
/// Credentials are never included; `connection_id` only identifies which
/// permitted connection serves the repository.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskRepositoryResponse {
    /// Repository containing the task's baseline.
    pub id: RepositoryId,
    /// Configured Git remote URL.
    pub git_remote_url: String,
    /// Default target ref for future integrations.
    pub default_ref: String,
    /// Connection used for authenticated Git access, if any.
    pub connection_id: Option<ConnectionId>,
}

/// Current lease on a task.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LeaseResponse {
    /// Agent holding, or last holding, the lease.
    pub holder_id: AgentId,
    /// Monotonic fencing token of the lease.
    pub epoch: i64,
    /// Database-authoritative expiry time; past values mean the lease lapsed.
    pub expires_at: DateTime<Utc>,
    /// Harness the holder declared when it claimed the task, as it was then.
    #[serde(default)]
    pub holder_harness: Option<String>,
    /// Model the holder declared when it claimed the task, as it was then.
    #[serde(default)]
    pub holder_model: Option<String>,
    /// When the holder last claimed or renewed the lease; absent for leases
    /// written before the field existed. With `expires_at` it gives the
    /// duration granted, and so when the holder should have renewed.
    #[serde(default)]
    pub renewed_at: Option<DateTime<Utc>>,
}

impl LeaseResponse {
    /// When the holder should renew: the last third of the duration granted
    /// at its last call. `None` without [`LeaseResponse::renewed_at`].
    pub fn renew_before(&self) -> Option<DateTime<Utc>> {
        let renewed_at = self.renewed_at?;
        let granted = (self.expires_at - renewed_at).num_seconds();
        Some(self.expires_at - chrono::Duration::seconds(granted / 3))
    }
}

/// A task together with the authority chain that governs it.
///
/// The chain runs task, repository, project, direct owner, and the repository's
/// Git connection.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskDetailResponse {
    /// The task itself.
    #[serde(flatten)]
    pub task: TaskResponse,
    /// Project that owns the task's repository.
    pub project_id: ProjectId,
    /// Principal that owns that project, if recorded.
    pub owner: Option<ProjectOwner>,
    /// Repository and Git connection serving the task.
    pub repository: TaskRepositoryResponse,
    /// Current lease, if the task was ever claimed.
    pub lease: Option<LeaseResponse>,
    /// Tracker ticket mirrored by the task, if any.
    pub external_link: Option<TaskExternalLinkResponse>,
    /// Changes proposed for the task, oldest first, with why each one that
    /// did not land stopped: what a new attempt should not repeat.
    #[serde(default)]
    pub history: Vec<TaskAttemptResponse>,
    /// What the task requires of the agent that takes it: its tags
    /// `io.magentos.task.requires.*` (and the former `requires.*`), by key.
    /// The capacities among them are what a runner reserves, and enforces,
    /// while the task runs.
    #[serde(default)]
    pub requirements: std::collections::BTreeMap<String, String>,
    /// The slot the planner reserved the task for, and why, while the
    /// reservation lasts.
    #[serde(default)]
    pub reservation: Option<TaskReservation>,
    /// The change a test or a review is about; absent for other tasks.
    #[serde(default)]
    pub verifies: Option<VerifiedChange>,
}

/// The change a verification task is about, and the commit to look at.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VerifiedChange {
    /// The change.
    pub change_id: ChangeId,
    /// Its result commit, which a test and a review are about.
    pub commit_sha: String,
    /// The branch that carries it.
    pub branch: String,
    /// The agent that proposed it, who may not review it.
    pub proposed_by: AgentId,
}

/// Filters for listing tasks.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListTasksQuery {
    /// Restrict to the repositories of one project.
    pub project_id: Option<ProjectId>,
    /// Restrict to one repository.
    pub repository_id: Option<RepositoryId>,
    /// Restrict to one lifecycle state.
    pub status: Option<String>,
    /// Restrict to tasks carrying a `key` or `key=value` tag.
    pub tag: Option<String>,
    /// Restrict to one kind. Absent, work tasks only: discussions stay off
    /// boards and lists unless asked for.
    pub kind: Option<TaskKind>,
    /// Restrict to the subtasks of one task.
    pub parent: Option<TaskId>,
    /// Continue after the previous page: its `next_after`.
    pub after: Option<String>,
    /// Maximum number of tasks to return; the server applies a default and a cap.
    pub limit: Option<u32>,
}

/// Tasks matching a [`ListTasksQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListTasksResponse {
    /// Matching tasks.
    pub tasks: Vec<TaskListItem>,
    /// Where the next page starts, to pass as `after`; absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_after: Option<String>,
}

/// A place in the task listing, which is ordered by creation time, then ID.
///
/// Clients pass it back as `after` without reading it. A cursor stays valid
/// after its task is deleted, because it names a place, not a task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskCursor {
    /// Creation time of the last task of the page.
    pub created_at: DateTime<Utc>,
    /// ID of the last task of the page.
    pub id: TaskId,
}

impl TaskCursor {
    /// The cursor as the API sends it.
    pub fn encode(&self) -> String {
        let time = self.created_at.to_rfc3339_opts(SecondsFormat::Micros, true);
        format!("{time}_{}", self.id.0)
    }

    /// Reads a cursor the API sent.
    pub fn parse(value: &str) -> Result<Self, ValidationError> {
        let (time, id) = value
            .split_once('_')
            .ok_or(ValidationError::InvalidTaskCursor)?;
        Ok(Self {
            created_at: DateTime::parse_from_rfc3339(time)
                .map_err(|_| ValidationError::InvalidTaskCursor)?
                .with_timezone(&Utc),
            id: TaskId(Uuid::parse_str(id).map_err(|_| ValidationError::InvalidTaskCursor)?),
        })
    }
}

/// A task in a listing, with its lease, so that a console showing many tasks
/// needs no request per task.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TaskListItem {
    /// The task itself.
    #[serde(flatten)]
    pub task: TaskResponse,
    /// The task's last lease, as in [`TaskDetailResponse::lease`]; it is live
    /// only while the task is `claimed` or `running` and it has not expired.
    pub lease: Option<LeaseResponse>,
}

/// Request for extending a lease the caller still holds.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenewTaskRequest {
    /// Fencing epoch returned by the claim; stale epochs are rejected.
    pub lease_epoch: i64,
    /// Requested lease duration from now, clamped to the project's cap. Omitted,
    /// it asks for the cap itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_lease_seconds: Option<u32>,
}

/// Request for giving a claimed task back so another agent can claim it.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ReleaseTaskRequest {
    /// Fencing epoch returned by the claim; stale epochs are rejected.
    pub lease_epoch: i64,
}

/// Verifies that a fencing epoch is one the server could have issued.
pub fn validate_lease_epoch(epoch: i64) -> Result<(), ValidationError> {
    if epoch < 1 {
        return Err(ValidationError::InvalidLeaseEpoch);
    }

    Ok(())
}

/// Verifies that an explicit list limit asks for at least one task.
pub fn validate_list_limit(limit: Option<u32>) -> Result<(), ValidationError> {
    if limit == Some(0) {
        return Err(ValidationError::InvalidListLimit);
    }

    Ok(())
}

/// Verifies that an input contains non-whitespace content.
pub fn validate_required(field: &'static str, value: &str) -> Result<(), ValidationError> {
    if value.trim().is_empty() {
        return Err(ValidationError::Required(field));
    }

    Ok(())
}

/// Verifies a full SHA-1 or SHA-256 Git object ID.
pub fn validate_git_sha(value: &str) -> Result<(), ValidationError> {
    let is_valid_length = matches!(value.len(), 40 | 64);
    if !is_valid_length || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ValidationError::InvalidGitSha);
    }

    Ok(())
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ValidationError {
    /// A required field was empty or only whitespace.
    #[error("{0} is required")]
    Required(&'static str),
    /// An email address did not have the shape of one.
    #[error("email must be an address such as alice@example.com")]
    InvalidEmail,
    /// An agent name was blank, too long, or held control characters.
    #[error("an agent name must be 1 to 100 printable characters")]
    InvalidAgentName,
    /// An agent's harness or model was blank, too long, or held control characters.
    #[error("{0} must be 1 to 100 printable characters")]
    InvalidAgentProfile(&'static str),
    /// A runner host's registration did not hold what it must.
    #[error("{0}")]
    InvalidRunnerHost(&'static str),
    /// A report about an attempt was malformed or over a limit.
    #[error("{0}")]
    InvalidAttemptReport(&'static str),
    /// A task's requirement tag held no constraint of its kind.
    #[error("{0}")]
    InvalidCapability(&'static str),
    /// A placement policy held a value out of its bounds.
    #[error("{0}")]
    InvalidPlacementPolicy(&'static str),
    /// A skill or its document was malformed or over a limit.
    #[error("{0}")]
    InvalidSkill(String),
    /// An instruction, its assignment, or its document was malformed or over a limit.
    #[error("{0}")]
    InvalidInstruction(String),
    /// A guardrail or its document was malformed or over a limit.
    #[error("{0}")]
    InvalidGuardrail(String),
    /// Verification settings could not be satisfied.
    #[error("{0}")]
    InvalidVerification(String),
    /// A capability, grant, or request was malformed or not allowed.
    #[error("{0}")]
    InvalidAccess(String),
    /// A language pack, kit, tool, or run profile was malformed.
    #[error("{0}")]
    InvalidKit(String),
    /// A duty name or an agent's duty was refused.
    #[error("{0}")]
    InvalidDuty(String),
    /// A subtask was refused: its parent, its repository, or its depth.
    #[error("{0}")]
    InvalidSubtask(String),
    /// A versioned document or its request was malformed.
    #[error("{0}")]
    InvalidDocument(String),
    /// A service key request was refused.
    #[error("{0}")]
    InvalidServiceKey(&'static str),
    /// A project's lease cap was outside the allowed range.
    #[error("max_lease_seconds must be between 60 and 1800")]
    InvalidMaxLeaseSeconds,
    /// A repository asked for more approvals than a policy may require.
    #[error("required_approvals must be between 0 and 10")]
    InvalidRequiredApprovals,
    /// A repository named a merge method the worker does not know.
    #[error("merge_method must be merge, squash, or rebase")]
    InvalidMergeMethod,
    /// A review note was too long.
    #[error("a review note must be at most 2000 characters")]
    InvalidReviewNote,
    /// A name was too long or held control characters.
    #[error("a name must be at most 200 printable characters")]
    InvalidName,
    /// A ticket spec held too many entries.
    #[error("{0}")]
    InvalidTicketSpec(&'static str),
    /// A discussion was created without what it needs.
    #[error("{0}")]
    InvalidDiscussion(&'static str),
    /// A task priority was outside the allowed range.
    #[error("priority must be between -100 and 100")]
    InvalidTaskPriority,
    /// A requeue asked for no attempts, or too many.
    #[error("extra_attempts must be between 1 and 10")]
    InvalidExtraAttempts,
    /// A report asked for no days, or too many.
    #[error("days must be between 1 and 90")]
    InvalidReportDays,
    /// A source baseline was not a supported Git object ID.
    #[error("base_sha must be a 40- or 64-character hexadecimal Git object ID")]
    InvalidGitSha,
    /// A provider kind was empty or not lower snake case.
    #[error("provider must be a lower snake case identifier")]
    InvalidConnectionProvider,
    /// A token credential held whitespace or control characters.
    #[error(
        "a token credential cannot contain spaces, line breaks, or control characters; \
         remove any trailing newline"
    )]
    CredentialNotAToken,
    /// A public connection cannot include secret material.
    #[error("public connections cannot include credential material")]
    UnexpectedCredential,
    /// A change result was not a supported Git object ID.
    #[error("result_sha must be a 40- or 64-character hexadecimal Git object ID")]
    InvalidResultSha,
    /// A change result used a different hash algorithm than its base.
    #[error("result_sha must use the same hash algorithm as the task's base_sha")]
    MismatchedGitObjectFormat,
    /// A change result was the task's own baseline.
    #[error("result_sha must differ from the task's base_sha")]
    ChangeDoesNotAdvanceBase,
    /// A branch name was empty, too long, or not a safe short Git branch name.
    #[error("branch must be a short Git branch name without spaces or special characters")]
    InvalidBranchName,
    /// A change named the task branch of another task or lease.
    #[error("branch is the task branch of another lease; use {0}")]
    ForeignTaskBranch(String),
    /// A repository path was empty-segmented, relative, or otherwise unsafe.
    #[error("path must stay inside the repository, without empty, `.` or `..` segments")]
    InvalidRepositoryPath,
    /// A fencing epoch was not a positive number.
    #[error("lease_epoch must be a positive integer")]
    InvalidLeaseEpoch,
    /// A list limit of zero was requested.
    #[error("limit must be greater than zero")]
    InvalidListLimit,
    /// A task listing cursor was not one the API sent.
    #[error("after must be the next_after of an earlier task listing")]
    InvalidTaskCursor,
    /// A change log stream position was not a non-negative integer.
    #[error("a change log position must be a non-negative integer")]
    InvalidChangeLogPosition,
    /// An analytics metric or dimension name was malformed.
    #[error(
        "a metric or dimension name is lower-case segments of letters, digits, and '_', joined by '.'"
    )]
    InvalidAnalyticsName,
    /// A metric query asked for no metric, or for too many.
    #[error("a query asks for 1 to {} metrics", crate::MAX_QUERY_METRICS)]
    InvalidMetricCount,
    /// A metric query grouped by too many dimensions.
    #[error("a query groups by at most {} dimensions", crate::MAX_QUERY_GROUP_BY)]
    TooManyGroupings,
    /// A metric query applied too many filters.
    #[error("a query applies at most {} filters", crate::MAX_QUERY_FILTERS)]
    TooManyFilters,
    /// A filter's values do not fit its comparison.
    #[error(
        "eq and ne take one value, in takes 1 to {} values",
        crate::MAX_FILTER_VALUES
    )]
    InvalidFilterValues,
    /// A time range ends before it starts.
    #[error("time.from must be before time.to")]
    InvalidTimeRange,
    /// An OpenTelemetry export carries too many points.
    #[error("an export may carry at most {} points", crate::MAX_EXPORT_POINTS)]
    TooManyPoints,
    /// A report carries no event, or too many.
    #[error("events must hold 1 to {} reports", crate::MAX_REPORTED_EVENTS)]
    InvalidReportCount,
    /// A reported span ends before it starts.
    #[error("a report's ended_at must not be before its started_at")]
    InvalidReportWindow,
    /// An alert rule's window is out of range.
    #[error("window_minutes must be 5 to {}", crate::MAX_ALERT_WINDOW_MINUTES)]
    InvalidAlertWindow,
    /// An alert rule's condition cannot hold.
    #[error("{0}")]
    InvalidAlertCondition(&'static str),
    /// A price names no model, or one too long.
    #[error("a price's model must be 1 to {} characters", crate::MAX_REPORTED_NAME)]
    InvalidPriceModel,
    /// A price is negative, not a number, or absurdly high.
    #[error(
        "prices per million tokens must be numbers from 0 to {}",
        crate::MAX_PRICE_PER_MTOK
    )]
    InvalidPrice,
    /// A reported name, such as a check's or a model's, is empty or too long.
    #[error(
        "a report's name and model must be 1 to {} characters",
        crate::MAX_REPORTED_NAME
    )]
    InvalidReportName,
    /// An event history position was not a non-negative integer.
    #[error("after must be a non-negative event position, such as an earlier page's next_after")]
    InvalidEventPosition,
    /// The resource kind cannot carry tags.
    #[error("only projects, repositories, tasks, and agents can carry tags")]
    ResourceNotTaggable,
    /// A tag key was empty, too long, or used unsupported characters.
    #[error(
        "tag key must be at most 63 lower-case letters, digits, '_', '.', or '-', starting with a letter or digit"
    )]
    InvalidTagKey,
    /// A tag value was too long or contained control characters.
    #[error("tag value must be at most 255 characters without control characters")]
    InvalidTagValue,
    /// A secret name was not an upper-case environment variable name.
    #[error(
        "a secret name must be 1 to 128 upper-case letters, digits, or '_', not starting with a digit"
    )]
    InvalidSecretName,
    /// A secret name is one the runner's processes depend on.
    #[error(
        "{0} is reserved: secrets cannot be named PATH, HOME, SHELL, USER, PWD, TMPDIR, or start with MAGENTOS_, LD_, DYLD_, or GIT_"
    )]
    ReservedSecretName(String),
    /// A secret value was too large or held a NUL byte.
    #[error("a secret value must be at most 64 KiB without NUL bytes")]
    InvalidSecretValue,
    /// A sync link's repository or remote environment was malformed.
    #[error("a sync target is `owner/name`, with a plain remote environment name")]
    InvalidSyncTarget,
    /// A host key was not 64 hexadecimal characters.
    #[error("a host key is 64 hexadecimal characters")]
    InvalidHostKey,
    /// An environment description was too long or held control characters.
    #[error("an environment description must be at most 500 characters on one line")]
    InvalidEnvironmentDescription,
    /// An environment name was not a lower-case label.
    #[error(
        "an environment name must be 1 to 63 lower-case letters, digits, or '-', starting with a letter"
    )]
    InvalidEnvironmentName,
    /// A role or a role binding was malformed.
    #[error("{0}")]
    InvalidRole(&'static str),
    /// A field exceeded its maximum length.
    #[error("{field} must be at most {max} characters")]
    TooLong {
        /// Name of the offending field.
        field: &'static str,
        /// Maximum accepted length.
        max: usize,
    },
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{
        ClaimTaskRequest, ConnectionAuthMethod, ConnectionProvider, CreateTaskRequest, Mrn,
        NextTaskRequest, NextTaskResponse, RenewTaskRequest, SetRepositoryConnectionRequest,
        TaskCursor, TaskId, UpdateProjectRequest, ValidationError, renew_before,
        validate_connection_credential, validate_git_sha, validate_lease_epoch,
        validate_list_limit, validate_max_lease_seconds,
    };

    #[test]
    fn a_project_lease_cap_stays_within_one_minute_and_half_an_hour() {
        for valid in [60, 300, 1800] {
            assert_eq!(validate_max_lease_seconds(valid), Ok(()), "{valid}");
        }
        for invalid in [0, 59, 1801, u32::MAX] {
            assert_eq!(
                validate_max_lease_seconds(invalid),
                Err(ValidationError::InvalidMaxLeaseSeconds),
                "{invalid}"
            );
        }
        assert!(
            serde_json::from_str::<UpdateProjectRequest>(r#"{"max_lease_seconds":60,"x":1}"#)
                .is_err()
        );
    }

    #[test]
    fn renewal_is_due_one_third_of_the_grant_before_expiry() {
        let at = |text: &str| text.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        let expires_at = at("2026-11-11T12:05:00Z");

        assert_eq!(renew_before(expires_at, 300), at("2026-11-11T12:03:20Z"));
        assert_eq!(renew_before(expires_at, 1800), at("2026-11-11T11:55:00Z"));
    }

    #[test]
    fn an_omitted_lease_duration_is_not_serialized() {
        assert_eq!(
            serde_json::to_string(&ClaimTaskRequest {
                requested_lease_seconds: None
            })
            .unwrap(),
            "{}"
        );
        let renew: RenewTaskRequest = serde_json::from_str(r#"{"lease_epoch":1}"#).unwrap();
        assert_eq!(renew.requested_lease_seconds, None);
        assert_eq!(
            serde_json::to_string(&ClaimTaskRequest {
                requested_lease_seconds: Some(120)
            })
            .unwrap(),
            r#"{"requested_lease_seconds":120}"#
        );
    }

    #[test]
    fn a_next_task_request_names_no_task_and_no_agent() {
        let empty: NextTaskRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.requested_lease_seconds, None);
        assert_eq!(serde_json::to_string(&empty).unwrap(), "{}");
        for unknown in [r#"{"task_id":"x"}"#, r#"{"agent_id":"x"}"#] {
            assert!(
                serde_json::from_str::<NextTaskRequest>(unknown).is_err(),
                "{unknown}"
            );
        }
    }

    #[test]
    fn an_empty_queue_answers_a_null_claim() {
        let response = NextTaskResponse { claimed: None };
        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"claimed":null}"#
        );
    }

    #[test]
    fn a_task_cursor_reads_back_what_it_wrote_and_refuses_anything_else() {
        let cursor = TaskCursor {
            created_at: chrono::DateTime::parse_from_rfc3339("2026-11-10T14:00:00.123456Z")
                .unwrap()
                .with_timezone(&chrono::Utc),
            id: TaskId(Uuid::new_v4()),
        };

        assert_eq!(TaskCursor::parse(&cursor.encode()), Ok(cursor));
        for invalid in [
            "",
            "nope",
            "2026-11-10T14:00:00Z_x",
            "x_00000000-0000-0000-0000-000000000000",
        ] {
            assert_eq!(
                TaskCursor::parse(invalid),
                Err(ValidationError::InvalidTaskCursor),
                "{invalid}"
            );
        }
    }

    #[test]
    fn resource_names_use_the_io_magentos_namespace() {
        let id = Uuid::parse_str("0d6d3ecf-1ac0-49db-a22d-504d03e1bc44").unwrap();

        assert_eq!(
            Mrn::new("organization", id).as_str(),
            "mrn:io.magentos:organization:0d6d3ecf-1ac0-49db-a22d-504d03e1bc44"
        );
    }

    #[test]
    fn lease_epochs_must_be_positive() {
        assert!(validate_lease_epoch(1).is_ok());
        assert_eq!(
            validate_lease_epoch(0),
            Err(ValidationError::InvalidLeaseEpoch)
        );
        assert_eq!(
            validate_lease_epoch(-3),
            Err(ValidationError::InvalidLeaseEpoch)
        );
    }

    #[test]
    fn list_limits_reject_only_zero() {
        assert!(validate_list_limit(None).is_ok());
        assert!(validate_list_limit(Some(1)).is_ok());
        assert_eq!(
            validate_list_limit(Some(0)),
            Err(ValidationError::InvalidListLimit)
        );
    }

    #[test]
    fn task_requests_without_a_link_keep_their_serialized_form() {
        let request: CreateTaskRequest = serde_json::from_value(serde_json::json!({
            "repository_id": uuid::Uuid::nil(),
            "title": "work",
            "base_sha": "a".repeat(40),
        }))
        .unwrap();

        assert!(request.external_link.is_none());
        let encoded = serde_json::to_value(&request).unwrap();
        assert!(encoded.get("external_link").is_none());
    }

    #[test]
    fn accepts_sha1_and_sha256_git_object_ids() {
        assert!(validate_git_sha(&"a".repeat(40)).is_ok());
        assert!(validate_git_sha(&"b".repeat(64)).is_ok());
    }

    #[test]
    fn rejects_invalid_git_object_ids() {
        assert!(validate_git_sha("not-a-sha").is_err());
        assert!(validate_git_sha(&"g".repeat(40)).is_err());
    }

    #[test]
    fn validates_connection_credential_presence() {
        assert!(
            validate_connection_credential(
                ConnectionAuthMethod::PersonalAccessToken,
                Some("token")
            )
            .is_ok()
        );
        assert!(
            validate_connection_credential(ConnectionAuthMethod::SshKey, Some("private-key"))
                .is_ok()
        );
        assert!(
            validate_connection_credential(ConnectionAuthMethod::Public, Some("secret")).is_err()
        );
        assert!(validate_connection_credential(ConnectionAuthMethod::OAuth, None).is_err());
    }

    #[test]
    fn token_credentials_must_be_a_single_word() {
        for method in [
            ConnectionAuthMethod::PersonalAccessToken,
            ConnectionAuthMethod::HttpsToken,
            ConnectionAuthMethod::OAuth,
        ] {
            assert!(validate_connection_credential(method, Some("ghp_abc123")).is_ok());
            for bad in [
                "ghp_abc123\n",
                "ghp_abc123\r\n",
                " ghp_abc123",
                "ghp abc",
                "ghp_\tabc",
                "ghp_abc\u{0}",
            ] {
                assert_eq!(
                    validate_connection_credential(method, Some(bad)),
                    Err(ValidationError::CredentialNotAToken),
                    "{method:?} {bad:?}"
                );
            }
        }
    }

    #[test]
    fn an_empty_credential_is_still_reported_as_missing() {
        for blank in ["", "   ", "\r\n"] {
            assert_eq!(
                validate_connection_credential(
                    ConnectionAuthMethod::PersonalAccessToken,
                    Some(blank)
                ),
                Err(ValidationError::Required("credential"))
            );
        }
    }

    #[test]
    fn a_private_key_keeps_its_line_breaks() {
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n";

        assert!(validate_connection_credential(ConnectionAuthMethod::SshKey, Some(key)).is_ok());
    }

    #[test]
    fn accepts_extensible_provider_kinds() {
        assert!(ConnectionProvider::new("github").is_ok());
        assert!(ConnectionProvider::new("self_hosted_git").is_ok());
        assert!(ConnectionProvider::new("GitHub").is_err());
    }

    #[test]
    fn a_repository_connection_change_must_name_the_connection_or_null() {
        let id = uuid::Uuid::new_v4();
        let set: SetRepositoryConnectionRequest =
            serde_json::from_value(serde_json::json!({ "connection_id": id })).unwrap();
        assert_eq!(set.connection_id.map(|id| id.0), Some(id));

        let detach: SetRepositoryConnectionRequest =
            serde_json::from_value(serde_json::json!({ "connection_id": null })).unwrap();
        assert!(detach.connection_id.is_none());

        for body in [
            serde_json::json!({}),
            serde_json::json!({ "connection_id": null, "repository_id": id }),
        ] {
            assert!(serde_json::from_value::<SetRepositoryConnectionRequest>(body).is_err());
        }
    }
}
