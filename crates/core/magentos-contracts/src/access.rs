//! Access: what each capability is, who holds it where, and how an agent asks
//! for one it lacks.
//!
//! A [`CapabilityDescriptor`] is a module's declaration of one capability: its
//! name, who has it by default, the scopes it applies at, and whether an agent
//! may ask for it. The built-in list is [`BUILT_IN_CAPABILITIES`]; the
//! decisions (`decide`, `grant`, `request`, `answer`) are in
//! `magentos_domain::access`.
//!
//! A [`Grant`] gives one subject a capability at a scope, with [`Params`] that
//! can only narrow it and an expiry. A [`AccessRequest`] is an agent's ask for
//! a grant, answered by a person.

use std::{collections::BTreeMap, collections::BTreeSet, fmt, str::FromStr};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{AgentId, TaskId, UserId, ValidationError, capability};

/// Where a capability, grant, kit, or setting applies. Each scope contains the
/// ones after it, and only ever narrows what the wider one allows.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Scope {
    /// One tenant: everything of a customer of the deployment. Stored and
    /// served as `deployment` before tenants existed, which is still read.
    #[serde(alias = "deployment", alias = "instance")]
    Tenant,
    /// Every project of an organisation.
    Organization,
    /// One project.
    Project,
    /// One repository.
    Repository,
    /// One agent.
    Agent,
    /// One person's own layer: it only ever narrows.
    User,
}

impl Scope {
    /// Every scope, widest first.
    pub const ALL: [Self; 6] = [
        Self::Tenant,
        Self::Organization,
        Self::Project,
        Self::Repository,
        Self::Agent,
        Self::User,
    ];

    /// Its name in the database and in routes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tenant => "tenant",
            Self::Organization => "organization",
            Self::Project => "project",
            Self::Repository => "repository",
            Self::Agent => "agent",
            Self::User => "user",
        }
    }

    /// Parses a stored name.
    ///
    /// `deployment` and `instance`, the names of the top level before tenants,
    /// still parse, and mean the tenant.
    pub fn parse(value: &str) -> Option<Self> {
        if matches!(value, "deployment" | "instance") {
            return Some(Self::Tenant);
        }
        Self::ALL.into_iter().find(|scope| scope.as_str() == value)
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Scope {
    type Err = ValidationError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or(ValidationError::InvalidAccess(format!(
            "unknown scope `{value}`"
        )))
    }
}

/// The id of the tenant that holds everything created before tenants existed.
/// A [`ScopeRef`] without an id at the tenant scope names it.
pub const DEFAULT_TENANT_ID: Uuid = Uuid::from_u128(1);

/// A scope and the resource it names: the organisation, project, or
/// repository, and nothing for the deployment.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ScopeRef {
    /// The kind of scope.
    pub scope: Scope,
    /// The resource; absent for the deployment.
    pub id: Option<Uuid>,
}

impl ScopeRef {
    /// The whole deployment.
    pub const TENANT: Self = Self {
        scope: Scope::Tenant,
        id: None,
    };

    /// A tenant. The default one has no id of its own.
    pub fn tenant(id: Uuid) -> Self {
        Self::from_key(Scope::Tenant, id)
    }

    /// An agent.
    pub const fn agent(id: Uuid) -> Self {
        Self {
            scope: Scope::Agent,
            id: Some(id),
        }
    }

    /// A user's own layer.
    pub const fn user(id: Uuid) -> Self {
        Self {
            scope: Scope::User,
            id: Some(id),
        }
    }

    /// An organisation.
    pub const fn organization(id: Uuid) -> Self {
        Self {
            scope: Scope::Organization,
            id: Some(id),
        }
    }

    /// A project.
    pub const fn project(id: Uuid) -> Self {
        Self {
            scope: Scope::Project,
            id: Some(id),
        }
    }

    /// A repository.
    pub const fn repository(id: Uuid) -> Self {
        Self {
            scope: Scope::Repository,
            id: Some(id),
        }
    }

    /// The reference of `scope` stored as `key`, the one id every table keeps:
    /// the default tenant has no id here, as it has none in a request.
    pub fn from_key(scope: Scope, key: Uuid) -> Self {
        let id = (scope != Scope::Tenant || key != DEFAULT_TENANT_ID).then_some(key);
        Self { scope, id }
    }

    /// The scope a request names with an optional `scope` and `id`, as the
    /// routes and the CLI take them: no scope is the tenant, and a tenant's
    /// id of the default tenant is the same as none.
    pub fn of(scope: Option<Scope>, id: Option<Uuid>) -> Self {
        let scope = scope.unwrap_or(Scope::Tenant);
        match id {
            Some(id) => Self::from_key(scope, id),
            None => Self { scope, id: None },
        }
    }

    /// The id every table stores for the reference: the resource's, or the
    /// default tenant's for a tenant without one.
    pub fn key(&self) -> Uuid {
        self.id.unwrap_or(DEFAULT_TENANT_ID)
    }

    /// Whether the reference is well formed: a resource for every scope but
    /// the tenant, which names the default one without an id.
    pub fn is_well_formed(&self) -> bool {
        self.scope == Scope::Tenant || self.id.is_some()
    }
}

/// Everything wider than a resource, and the resource, widest first, ending
/// with the one a decision is about. The deployment is always first.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ScopeChain(pub Vec<ScopeRef>);

impl ScopeChain {
    /// A chain of only the tenant.
    pub fn tenant() -> Self {
        Self(vec![ScopeRef::TENANT])
    }

    /// A chain from `scopes`, which must be widest first. The deployment is
    /// added when missing.
    pub fn new(scopes: impl IntoIterator<Item = ScopeRef>) -> Self {
        let mut chain: Vec<ScopeRef> = scopes.into_iter().collect();
        if chain.first() != Some(&ScopeRef::TENANT) {
            chain.insert(0, ScopeRef::TENANT);
        }
        Self(chain)
    }

    /// The scope the chain ends at.
    pub fn target(&self) -> ScopeRef {
        self.0.last().copied().unwrap_or(ScopeRef::TENANT)
    }

    /// Whether `scope` is the target or one of the scopes wider than it.
    pub fn covers(&self, scope: &ScopeRef) -> bool {
        self.0.contains(scope)
    }

    /// The scopes wider than the target, widest first.
    pub fn parents(&self) -> &[ScopeRef] {
        self.0.split_last().map_or(&[], |(_, parents)| parents)
    }

    /// The chain's scopes of the given kinds, widest first: the layers a
    /// feature that allows only those kinds folds, outermost to innermost.
    pub fn layers<'a>(&'a self, allowed: &'a [Scope]) -> impl Iterator<Item = ScopeRef> + 'a {
        self.0
            .iter()
            .copied()
            .filter(move |node| allowed.contains(&node.scope))
    }

    /// The narrowest scope of the chain that is of kind `scope`, if any.
    pub fn at(&self, scope: Scope) -> Option<ScopeRef> {
        self.0.iter().copied().find(|node| node.scope == scope)
    }

    /// Whether the chain is widest first, with no scope twice and each one
    /// narrower than the one before. A chain may skip a kind: an agent that
    /// belongs to no repository goes from the project to the agent.
    pub fn is_well_formed(&self) -> bool {
        self.0.first() == Some(&ScopeRef::TENANT)
            && self.0.iter().all(ScopeRef::is_well_formed)
            && self.0.windows(2).all(|pair| pair[0].scope < pair[1].scope)
    }
}

/// A limit a grant puts on a capability, such as the hosts it reaches.
///
/// A value is narrower than another when it allows no more: fewer hosts, a
/// lower number, a flag that is off where the other is on.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ParamValue {
    /// A set of allowed names, such as network hosts.
    Set(BTreeSet<String>),
    /// An upper bound, such as a time in seconds.
    Max(u64),
    /// Whether something is allowed.
    Flag(bool),
}

impl ParamValue {
    /// Whether this value allows nothing that `limit` does not.
    pub fn within(&self, limit: &Self) -> bool {
        match (self, limit) {
            (Self::Set(value), Self::Set(limit)) => value.is_subset(limit),
            (Self::Max(value), Self::Max(limit)) => value <= limit,
            (Self::Flag(value), Self::Flag(limit)) => !value || *limit,
            _ => false,
        }
    }

    /// The narrower of two values of the same kind, when they are.
    pub fn narrow(&self, other: &Self) -> Option<Self> {
        match (self, other) {
            (Self::Set(a), Self::Set(b)) => Some(Self::Set(a.intersection(b).cloned().collect())),
            (Self::Max(a), Self::Max(b)) => Some(Self::Max(*a.min(b))),
            (Self::Flag(a), Self::Flag(b)) => Some(Self::Flag(*a && *b)),
            _ => None,
        }
    }
}

/// The limits of a grant or request, by name. No limits means the capability
/// unrestricted, as far as the holder's own capability reaches.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Params(pub BTreeMap<String, ParamValue>);

impl Params {
    /// No limits.
    pub fn none() -> Self {
        Self::default()
    }

    /// Limits with one named value.
    pub fn with(name: &str, value: ParamValue) -> Self {
        Self(BTreeMap::from([(name.to_owned(), value)]))
    }

    /// Whether these limits allow nothing that `limit` does not: every limit
    /// of `limit` is kept, or tightened, here. No limits at all is the widest.
    pub fn within(&self, limit: &Self) -> bool {
        limit
            .0
            .iter()
            .all(|(name, bound)| self.0.get(name).is_some_and(|value| value.within(bound)))
    }

    /// The limits both allow. A name only one has is kept, because the other
    /// does not limit it.
    pub fn narrow(&self, other: &Self) -> Self {
        let mut narrowed = self.0.clone();
        for (name, value) in &other.0 {
            narrowed
                .entry(name.clone())
                .and_modify(|current| {
                    if let Some(both) = current.narrow(value) {
                        *current = both;
                    }
                })
                .or_insert_with(|| value.clone());
        }
        Self(narrowed)
    }

    /// The named set, when the limits have one.
    pub fn set(&self, name: &str) -> Option<&BTreeSet<String>> {
        match self.0.get(name) {
            Some(ParamValue::Set(set)) => Some(set),
            _ => None,
        }
    }
}

/// How much a capability can do when misused.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Risk {
    /// Reads, or changes that are easily undone.
    Low,
    /// Reaches the network, runs arbitrary code, or changes who may do what:
    /// a person answers each request for it, and it is always audited.
    High,
}

/// Who has a capability without any grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Defaults {
    /// The operator token and administrators.
    pub operator: bool,
    /// Agents.
    pub agent: bool,
    /// Members who are not administrators.
    pub member: bool,
}

/// A module's declaration of one capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapabilityDescriptor {
    /// Stable name in the `io.magentos` namespace.
    pub name: &'static str,
    /// The module that offers it. A capability whose module is off is never
    /// allowed.
    pub module: &'static str,
    /// Who has it without a grant.
    pub defaults: Defaults,
    /// The scopes a grant of it may name.
    pub scopes: &'static [Scope],
    /// How much harm misuse does.
    pub risk: Risk,
    /// Whether an agent may be granted it at all. A capability that is not
    /// is above every agent's ceiling, whatever an administrator tries.
    pub agent_grantable: bool,
    /// Whether an agent may ask for it when it lacks it.
    pub requestable: bool,
    /// The longest a grant to an agent may last, in seconds.
    pub max_ttl_seconds: u64,
    /// The names of the limits a grant of it may carry.
    pub params: &'static [&'static str],
}

/// The scopes each feature may be set at. Every one is a subset of the
/// hierarchy, in the same order, so a feature's layers fold outermost first.
pub mod scopes {
    use super::Scope;

    /// Every scope.
    pub const ALL: &[Scope] = &Scope::ALL;
    /// Capabilities and role bindings: where a person or agent may act.
    pub const ROLES: &[Scope] = &[
        Scope::Tenant,
        Scope::Organization,
        Scope::Project,
        Scope::Agent,
    ];
    /// Kit settings and images.
    pub const KITS: &[Scope] = &[
        Scope::Tenant,
        Scope::Organization,
        Scope::Project,
        Scope::Repository,
    ];
    /// Versioned documents.
    pub const DOCUMENTS: &[Scope] = &Scope::ALL;
    /// Guardrails and verification settings.
    pub const GUARDRAILS: &[Scope] = &[Scope::Organization, Scope::Project, Scope::Repository];
    /// Instructions.
    pub const INSTRUCTIONS: &[Scope] = &[
        Scope::Organization,
        Scope::Project,
        Scope::Repository,
        Scope::Agent,
    ];
    /// Skills.
    pub const SKILLS: &[Scope] = &[Scope::Project, Scope::Repository, Scope::Agent];
    /// Secrets, variables and environments, besides the owner layer of a
    /// user-owned project, which is not a scope of the hierarchy.
    pub const SECRETS: &[Scope] = &[Scope::Organization, Scope::Project, Scope::Repository];
}

const ALL_SCOPES: &[Scope] = scopes::ALL;
const TENANT_ONLY: &[Scope] = &[Scope::Tenant];
const NARROW_SCOPES: &[Scope] = &[Scope::Organization, Scope::Project, Scope::Repository];
/// An hour: how long a grant to an agent lasts unless a capability says less.
pub const DEFAULT_GRANT_TTL_SECONDS: u64 = 3600;

const fn defaults(operator: bool, agent: bool, member: bool) -> Defaults {
    Defaults {
        operator,
        agent,
        member,
    }
}

/// A capability of the core: tasks, changes, agents, tags, and the catalog.
const fn core_capability(name: &'static str, defaults: Defaults) -> CapabilityDescriptor {
    CapabilityDescriptor {
        name,
        module: "core",
        defaults,
        scopes: ALL_SCOPES,
        risk: Risk::Low,
        agent_grantable: defaults.agent,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    }
}

/// Module that offers the web shell.
pub const MODULE_SHELL: &str = "shell";
/// Module that offers secrets.
pub const MODULE_SECRETS: &str = "secrets";
/// Module that offers access grants and requests.
pub const MODULE_ACCESS: &str = "access";
/// Module that offers command execution.
pub const MODULE_EXEC: &str = "exec";
/// Module that offers kits, language packs, and tools.
pub const MODULE_KITS: &str = "kits";
/// The modules that are on unless a deployment turns them off.
pub const ALWAYS_ON_MODULES: [&str; 4] = ["core", MODULE_ACCESS, MODULE_EXEC, MODULE_KITS];

/// Names of the capabilities that access, exec, and kits add. They are
/// declared with the others in [`crate::capability`].
pub mod access_capability {
    pub use crate::capability::{
        ACCESS_MANAGE, ACCESS_REQUEST, DELEGATION_MANAGE, DOCUMENT_MANAGE, EXEC_ANY, EXEC_NETWORK,
        EXEC_RUN, KIT_ENABLE, KIT_IMAGE_BUILD, KIT_MANAGE, PACK_DEFINE, TOOL_REGISTRY_MANAGE,
    };
}

/// Every capability the deployment knows, in the order `GET /v1/me` lists
/// them.
pub const BUILT_IN_CAPABILITIES: [CapabilityDescriptor; 35] = [
    core_capability(capability::TASK_READ, defaults(true, true, true)),
    core_capability(capability::TASK_CREATE, defaults(true, false, false)),
    core_capability(capability::TASK_DELETE, defaults(true, false, false)),
    core_capability(capability::TASK_LEASE, defaults(false, true, false)),
    core_capability(capability::TASK_RELEASE_OWN, defaults(false, true, false)),
    core_capability(capability::TASK_RELEASE_ANY, defaults(true, false, false)),
    core_capability(capability::CHANGE_READ, defaults(true, true, true)),
    core_capability(capability::CODE_READ, defaults(true, false, true)),
    core_capability(capability::CHANGE_PROPOSE, defaults(false, true, false)),
    core_capability(capability::CHANGE_REVIEW, defaults(true, false, false)),
    core_capability(capability::TAG_WRITE, defaults(true, false, false)),
    core_capability(capability::AGENT_MANAGE, defaults(true, false, false)),
    core_capability(capability::LOG_READ, defaults(true, false, false)),
    core_capability(capability::ATTEMPT_WATCH, defaults(true, false, true)),
    core_capability(capability::ATTEMPT_STEER, defaults(true, false, true)),
    core_capability(capability::EVENTS_EXPORT, defaults(true, false, false)),
    core_capability(capability::TASK_REQUEUE, defaults(true, false, false)),
    core_capability(capability::DELIVERY_MANAGE, defaults(true, false, false)),
    core_capability(capability::CATALOG_MANAGE, defaults(true, false, false)),
    CapabilityDescriptor {
        name: capability::SHELL_USE,
        module: MODULE_SHELL,
        defaults: defaults(true, false, false),
        scopes: TENANT_ONLY,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: capability::SECRET_MANAGE,
        module: MODULE_SECRETS,
        defaults: defaults(true, false, false),
        scopes: NARROW_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: capability::DOCUMENT_MANAGE,
        module: "core",
        defaults: defaults(true, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: capability::ENVIRONMENT_MANAGE,
        module: MODULE_SECRETS,
        defaults: defaults(true, false, false),
        scopes: NARROW_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: capability::TASK_SECRETS,
        module: MODULE_SECRETS,
        defaults: defaults(false, true, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: true,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::ACCESS_MANAGE,
        module: MODULE_ACCESS,
        defaults: defaults(true, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::ACCESS_REQUEST,
        module: MODULE_ACCESS,
        defaults: defaults(false, true, false),
        scopes: ALL_SCOPES,
        risk: Risk::Low,
        agent_grantable: true,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::DELEGATION_MANAGE,
        module: MODULE_ACCESS,
        defaults: defaults(true, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::EXEC_RUN,
        module: MODULE_EXEC,
        defaults: defaults(false, true, false),
        scopes: ALL_SCOPES,
        risk: Risk::Low,
        agent_grantable: true,
        requestable: true,
        max_ttl_seconds: DEFAULT_GRANT_TTL_SECONDS,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::EXEC_ANY,
        module: MODULE_EXEC,
        defaults: defaults(false, false, false),
        scopes: NARROW_SCOPES,
        risk: Risk::High,
        agent_grantable: true,
        requestable: true,
        max_ttl_seconds: DEFAULT_GRANT_TTL_SECONDS,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::EXEC_NETWORK,
        module: MODULE_EXEC,
        defaults: defaults(false, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: true,
        requestable: true,
        max_ttl_seconds: DEFAULT_GRANT_TTL_SECONDS,
        params: &["hosts"],
    },
    CapabilityDescriptor {
        name: access_capability::KIT_ENABLE,
        module: MODULE_KITS,
        defaults: defaults(true, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::Low,
        agent_grantable: true,
        requestable: true,
        max_ttl_seconds: DEFAULT_GRANT_TTL_SECONDS,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::KIT_MANAGE,
        module: MODULE_KITS,
        defaults: defaults(true, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::KIT_IMAGE_BUILD,
        module: MODULE_KITS,
        defaults: defaults(true, false, false),
        scopes: ALL_SCOPES,
        risk: Risk::High,
        agent_grantable: true,
        requestable: false,
        // A builder agent holds it for a working day, not an hour.
        max_ttl_seconds: 24 * 3600,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::PACK_DEFINE,
        module: MODULE_KITS,
        defaults: defaults(true, false, false),
        scopes: NARROW_SCOPES,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
    CapabilityDescriptor {
        name: access_capability::TOOL_REGISTRY_MANAGE,
        module: MODULE_KITS,
        defaults: defaults(true, false, false),
        scopes: TENANT_ONLY,
        risk: Risk::High,
        agent_grantable: false,
        requestable: false,
        max_ttl_seconds: 0,
        params: &[],
    },
];

/// Looks up a built-in capability.
pub fn built_in_capability(name: &str) -> Option<&'static CapabilityDescriptor> {
    BUILT_IN_CAPABILITIES
        .iter()
        .find(|descriptor| descriptor.name == name)
}

/// Who a grant is for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum GrantSubject {
    /// A signed-in person.
    User(UserId),
    /// An agent.
    Agent(AgentId),
}

impl GrantSubject {
    /// The subject's identifier.
    pub fn uuid(&self) -> Uuid {
        match self {
            Self::User(user) => user.0,
            Self::Agent(agent) => agent.0,
        }
    }

    /// Its kind as stored.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Agent(_) => "agent",
        }
    }
}

/// How a grant came about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "request_id", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum GrantSource {
    /// A person granted it.
    Manual,
    /// A person approved an agent's request.
    Request(Uuid),
}

/// A capability held by one subject at one scope.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Grant {
    /// The grant.
    pub id: Uuid,
    /// Who holds it.
    pub subject: GrantSubject,
    /// The capability, such as `io.magentos.exec.network`.
    pub capability: String,
    /// The limits it carries.
    pub params: Params,
    /// Where it applies, and everywhere below.
    pub scope: ScopeRef,
    /// When it lapses; absent for one that lasts until revoked.
    pub expires_at: Option<DateTime<Utc>>,
    /// Who granted it, when a user did.
    pub granted_by: Option<UserId>,
    /// How it came about.
    pub source: GrantSource,
    /// When it was granted.
    pub granted_at: DateTime<Utc>,
}

/// What a person asks to grant: [`Grant`] without what the server fills in.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GrantRequest {
    /// Who receives it.
    pub subject: GrantSubject,
    /// The capability.
    pub capability: String,
    /// The limits.
    #[serde(default)]
    pub params: Params,
    /// Where it applies.
    pub scope: ScopeRef,
    /// How many seconds it lasts; absent for until revoked, which a grant to
    /// an agent may not be.
    pub ttl_seconds: Option<u64>,
}

/// How far an agent's request got.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum RequestStatus {
    /// Waiting for a person.
    Pending,
    /// Approved, and a grant made.
    Approved,
    /// Refused.
    Denied,
    /// Nobody answered in time.
    Expired,
}

impl RequestStatus {
    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Expired => "expired",
        }
    }

    /// Parses a stored name.
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Pending, Self::Approved, Self::Denied, Self::Expired]
            .into_iter()
            .find(|status| status.as_str() == value)
    }
}

/// The longest reason an agent gives for a request, in characters.
pub const MAX_REQUEST_REASON: usize = 1000;
/// The most requests an agent has waiting.
pub const MAX_PENDING_REQUESTS_PER_AGENT: usize = 5;
/// How long a request waits for an answer, in seconds.
pub const REQUEST_EXPIRY_SECONDS: i64 = 24 * 3600;

/// What an agent sends to ask for a capability it lacks.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CapabilityRequest {
    /// The capability wanted, such as `io.magentos.exec.network`.
    pub capability: String,
    /// The limits wanted, such as the hosts, as JSON.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(with = "serde_json::Value"))]
    pub params: Params,
    /// Why, in a sentence. A person reads it; nothing acts on it.
    pub reason: String,
    /// The task the agent is working on, when it is.
    #[cfg_attr(feature = "schemars", schemars(with = "Option<String>"))]
    pub task_id: Option<TaskId>,
    /// The project, repository, or organisation the capability is for. The
    /// agent's own project when absent.
    #[cfg_attr(feature = "schemars", schemars(with = "Option<serde_json::Value>"))]
    pub scope: Option<ScopeRef>,
}

/// An agent's request as the API reports it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AccessRequest {
    /// The request.
    pub id: Uuid,
    /// The agent that asks.
    pub agent_id: AgentId,
    /// The capability wanted.
    pub capability: String,
    /// The limits wanted.
    pub params: Params,
    /// Where it is wanted.
    pub scope: ScopeRef,
    /// The agent's reason, untrusted text.
    pub reason: String,
    /// The task, when there is one.
    pub task_id: Option<TaskId>,
    /// How far it got.
    pub status: RequestStatus,
    /// When it was made.
    pub requested_at: DateTime<Utc>,
    /// Who answered, when a user did.
    pub answered_by: Option<UserId>,
    /// When it was answered.
    pub answered_at: Option<DateTime<Utc>>,
    /// The grant an approval made.
    pub grant_id: Option<Uuid>,
}

/// A person's answer to a request.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "answer", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum RequestAnswer {
    /// Grant what was asked, for the time the capability allows.
    Approve {
        /// How many seconds, at most the capability's limit.
        ttl_seconds: Option<u64>,
    },
    /// Grant less: narrower limits, or a shorter time.
    Narrow {
        /// The narrower limits.
        params: Params,
        /// How many seconds.
        ttl_seconds: Option<u64>,
    },
    /// Refuse.
    Deny,
}

/// Switches agent requests on or off at a scope.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DelegationSetting {
    /// Where it applies.
    pub scope: ScopeRef,
    /// Whether agents may ask for capabilities and kits here.
    pub enabled: bool,
}

/// Why a decision came out as it did, so a person can see which grant, role,
/// or limit decided.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Provenance {
    /// The caller's kind has it by default.
    Default,
    /// A grant gave it.
    Grant {
        /// The grant.
        id: Uuid,
    },
    /// No such capability.
    Unknown,
    /// Its module is off in this deployment.
    ModuleOff {
        /// The module.
        module: String,
    },
    /// The capability does not apply at this scope.
    ScopeNotAllowed,
    /// Agents may never hold it.
    AgentCeiling,
    /// Nobody grants it here, and the caller's kind lacks it.
    NotGranted,
    /// The asked limits go beyond what the caller has.
    ParamsTooWide,
}

/// The answer to "may this caller do this here?".
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Decision {
    /// Whether it is allowed.
    pub allowed: bool,
    /// What decided.
    pub because: Provenance,
    /// When denied: whether the caller, an agent, may ask for it.
    pub requestable: bool,
    /// When allowed by a grant: the limits it carries.
    pub params: Params,
}

impl Decision {
    /// Allowed, for `because`.
    pub fn allow(because: Provenance, params: Params) -> Self {
        Self {
            allowed: true,
            because,
            requestable: false,
            params,
        }
    }

    /// Denied, for `because`.
    pub fn deny(because: Provenance, requestable: bool) -> Self {
        Self {
            allowed: false,
            because,
            requestable,
            params: Params::none(),
        }
    }
}

/// A capability as `GET /v1/access/capabilities` reports it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CapabilityInfo {
    /// The name.
    pub name: String,
    /// The module that offers it.
    pub module: String,
    /// The scopes it applies at.
    pub scopes: Vec<Scope>,
    /// How much harm misuse does.
    pub risk: Risk,
    /// Whether an agent may be granted it.
    pub agent_grantable: bool,
    /// Whether an agent may ask for it.
    pub requestable: bool,
    /// The longest a grant to an agent lasts, in seconds.
    pub max_ttl_seconds: u64,
    /// The limits a grant may carry.
    pub params: Vec<String>,
}

impl From<&CapabilityDescriptor> for CapabilityInfo {
    fn from(descriptor: &CapabilityDescriptor) -> Self {
        Self {
            name: descriptor.name.to_owned(),
            module: descriptor.module.to_owned(),
            scopes: descriptor.scopes.to_vec(),
            risk: descriptor.risk,
            agent_grantable: descriptor.agent_grantable,
            requestable: descriptor.requestable,
            max_ttl_seconds: descriptor.max_ttl_seconds,
            params: descriptor
                .params
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        }
    }
}

/// A named bundle of capabilities, granted together.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    /// Reviews changes.
    Reviewer,
    /// Defines kits, packs, and images.
    KitAuthor,
    /// Lets agents run any command in a sandbox, with the network it names.
    ExecOperator,
}

impl Role {
    /// Every role.
    pub const ALL: [Self; 3] = [Self::Reviewer, Self::KitAuthor, Self::ExecOperator];

    /// Its name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reviewer => "reviewer",
            Self::KitAuthor => "kit-author",
            Self::ExecOperator => "exec-operator",
        }
    }

    /// Parses a role's name.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == name)
    }

    /// The capabilities it bundles.
    pub fn capabilities(self) -> &'static [&'static str] {
        match self {
            Self::Reviewer => &[capability::CHANGE_REVIEW],
            Self::KitAuthor => &[
                access_capability::KIT_MANAGE,
                access_capability::KIT_ENABLE,
                access_capability::PACK_DEFINE,
                access_capability::KIT_IMAGE_BUILD,
            ],
            Self::ExecOperator => &[
                access_capability::EXEC_RUN,
                access_capability::EXEC_ANY,
                access_capability::EXEC_NETWORK,
            ],
        }
    }

    /// The grants of this role for `subject` at `scope`. Limits that a
    /// capability declares are left out, so the caller adds them.
    pub fn grants(self, subject: GrantSubject, scope: ScopeRef) -> Vec<GrantRequest> {
        self.capabilities()
            .iter()
            .map(|capability| GrantRequest {
                subject,
                capability: (*capability).to_owned(),
                params: Params::none(),
                scope,
                ttl_seconds: None,
            })
            .collect()
    }
}

/// `GET /v1/access/capabilities`: every capability the deployment declares.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CapabilityListResponse {
    /// The capabilities, in the order `GET /v1/me` lists them.
    pub capabilities: Vec<CapabilityInfo>,
}

/// `GET /v1/access/grants`: live grants.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GrantListResponse {
    /// The grants, newest first.
    pub grants: Vec<Grant>,
}

/// `GET /v1/access/requests`: agents' requests.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RequestListResponse {
    /// The requests, newest first.
    pub requests: Vec<AccessRequest>,
}

/// `POST /v1/access/can`: may a subject use a capability here, and why?
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CanRequest {
    /// The capability.
    pub capability: String,
    /// The limits wanted.
    #[serde(default)]
    pub params: Params,
    /// Where; the deployment when absent.
    pub scope: Option<ScopeRef>,
    /// Whose capability; the caller's own when absent. Only an administrator
    /// asks about someone else.
    pub subject: Option<GrantSubject>,
    /// Whether the subject, a user, administers the deployment.
    #[serde(default)]
    pub admin: bool,
}

/// What `POST /v1/access/can` answers.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CanResponse {
    /// The decision and what decided it.
    pub decision: Decision,
    /// The scopes from the deployment down to where it was decided.
    pub chain: ScopeChain,
}

/// `GET /v1/access/delegation`: whether agents may ask, and where that is set.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DelegationResponse {
    /// The settings that apply at the scope, widest first.
    pub settings: Vec<DelegationSetting>,
    /// Whether agents may ask there, after every wider scope's setting.
    pub enabled: bool,
}

#[cfg(test)]
mod access_tests {
    use super::*;

    fn set(names: &[&str]) -> ParamValue {
        ParamValue::Set(names.iter().map(|name| (*name).to_owned()).collect())
    }

    #[test]
    fn a_value_is_within_a_limit_when_it_allows_no_more() {
        assert!(set(&["a"]).within(&set(&["a", "b"])));
        assert!(!set(&["a", "c"]).within(&set(&["a", "b"])));
        assert!(ParamValue::Max(5).within(&ParamValue::Max(5)));
        assert!(!ParamValue::Max(6).within(&ParamValue::Max(5)));
        assert!(ParamValue::Flag(false).within(&ParamValue::Flag(false)));
        assert!(!ParamValue::Flag(true).within(&ParamValue::Flag(false)));
        assert!(
            !ParamValue::Max(1).within(&set(&["a"])),
            "different kinds never nest"
        );
    }

    #[test]
    fn limits_are_within_when_every_limit_is_kept_and_no_limits_is_the_widest() {
        let wide = Params::with("hosts", set(&["a", "b"]));
        let narrow = Params::with("hosts", set(&["a"]));

        assert!(narrow.within(&wide));
        assert!(!wide.within(&narrow));
        assert!(
            narrow.within(&Params::none()),
            "anything is within no limit"
        );
        assert!(
            !Params::none().within(&narrow),
            "no limit is wider than a limit"
        );
    }

    #[test]
    fn narrowing_keeps_the_intersection_and_the_limits_only_one_side_has() {
        let a = Params::with("hosts", set(&["a", "b"]));
        let mut b = Params::with("hosts", set(&["b", "c"]));
        b.0.insert("memory".to_owned(), ParamValue::Max(4));

        let both = a.narrow(&b);

        assert_eq!(both.set("hosts").unwrap().iter().collect::<Vec<_>>(), ["b"]);
        assert_eq!(both.0.get("memory"), Some(&ParamValue::Max(4)));
    }

    #[test]
    fn a_chain_is_well_formed_widest_first() {
        let (organization, project) = (Uuid::new_v4(), Uuid::new_v4());
        let chain = ScopeChain::new([
            ScopeRef::organization(organization),
            ScopeRef::project(project),
        ]);

        assert!(chain.is_well_formed());
        assert_eq!(chain.0[0], ScopeRef::TENANT, "the deployment is added");
        assert_eq!(chain.target(), ScopeRef::project(project));
        assert!(chain.covers(&ScopeRef::organization(organization)));
        assert!(!chain.covers(&ScopeRef::repository(Uuid::new_v4())));
        assert!(!ScopeChain(vec![ScopeRef::project(project), ScopeRef::TENANT]).is_well_formed());
        assert!(
            !ScopeRef {
                scope: Scope::Project,
                id: None
            }
            .is_well_formed()
        );
    }

    #[test]
    fn scopes_and_statuses_round_trip_through_their_names() {
        for scope in Scope::ALL {
            assert_eq!(Scope::parse(scope.as_str()), Some(scope));
        }
        for status in [
            RequestStatus::Pending,
            RequestStatus::Approved,
            RequestStatus::Denied,
            RequestStatus::Expired,
        ] {
            assert_eq!(RequestStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!("project".parse::<Scope>().unwrap(), Scope::Project);
        assert!("galaxy".parse::<Scope>().is_err());
        let json = serde_json::to_string(&Params::with("hosts", set(&["a"]))).unwrap();
        assert_eq!(json, r#"{"hosts":["a"]}"#);
        assert_eq!(
            serde_json::from_str::<Params>(&json).unwrap(),
            Params::with("hosts", set(&["a"]))
        );
    }
}
