//! Access: who may do what, where, and how an agent asks for more.
//!
//! One module answers every "may this caller do this here?": the API's route
//! guards, `GET /v1/me`, the runner before each command, and the explanations
//! the CLI, the terminal UI, and the web console show. It holds the registry
//! of capabilities, the agent ceiling, the no-escalation rule, expiry, and
//! the rules for agents' requests.
//!
//! The module is pure. [`Access`] borrows a snapshot of the grants and
//! settings, which storage loads, and returns what to persist; it persists
//! nothing itself.
//!
//! Three rules hold everywhere:
//!
//! - A grant never gives more than its granter holds: the same capability, at
//!   a scope inside the granter's, with limits at least as narrow.
//! - Some capabilities are above every agent's ceiling and are never
//!   granted to one, whatever an administrator tries.
//! - A grant to an agent always ends, within the capability's limit.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{
    ALWAYS_ON_MODULES, AccessRequest, BUILT_IN_CAPABILITIES,
    CapabilityDescriptor, CapabilityRequest, DEFAULT_GRANT_TTL_SECONDS, Decision,
    DelegationSetting, Grant, GrantRequest, GrantSource, GrantSubject, MAX_PENDING_REQUESTS_PER_AGENT,
    MAX_REQUEST_REASON, Params, Principal, Provenance, REQUEST_EXPIRY_SECONDS, RequestAnswer,
    RequestStatus, ScopeChain, ScopeRef, access_capability,
};
use thiserror::Error;
use uuid::Uuid;

/// What went wrong declaring capabilities.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum RegistryError {
    /// Two capabilities share a name.
    #[error("capability {0} is declared twice")]
    Duplicate(String),
    /// A name is outside the `io.magentos` namespace.
    #[error("capability {0} is not in the io.magentos namespace")]
    Namespace(String),
    /// A capability names no scope.
    #[error("capability {0} applies at no scope")]
    NoScope(String),
}

/// Why a grant, request, or answer was refused.
#[derive(Debug, Eq, Error, PartialEq)]
pub enum Refusal {
    /// The caller may not do this, whatever the arguments.
    #[error("{0}")]
    Forbidden(String),
    /// The caller may do it, but not as asked: it would give more than they
    /// hold.
    #[error("{0}")]
    Escalation(String),
    /// The arguments are malformed.
    #[error("{0}")]
    Invalid(String),
    /// Something already settled it.
    #[error("{0}")]
    Conflict(String),
}

fn forbidden(text: impl Into<String>) -> Refusal {
    Refusal::Forbidden(text.into())
}

fn invalid(text: impl Into<String>) -> Refusal {
    Refusal::Invalid(text.into())
}

/// Every capability the deployment declares, and which modules are on.
#[derive(Clone, Debug)]
pub struct Registry {
    descriptors: Vec<CapabilityDescriptor>,
    modules: BTreeSet<String>,
}

impl Registry {
    /// The built-in capabilities, with the modules that are always on.
    pub fn built_in() -> Self {
        Self::new(BUILT_IN_CAPABILITIES)
            .expect("the built-in capabilities are valid")
            .with_modules(ALWAYS_ON_MODULES)
    }

    /// A registry of `descriptors`, none of whose modules is on yet but the
    /// core.
    pub fn new(
        descriptors: impl IntoIterator<Item = CapabilityDescriptor>,
    ) -> Result<Self, RegistryError> {
        let descriptors: Vec<_> = descriptors.into_iter().collect();
        let mut seen = BTreeSet::new();
        for descriptor in &descriptors {
            if !descriptor.name.starts_with("io.magentos.") {
                return Err(RegistryError::Namespace(descriptor.name.to_owned()));
            }
            if descriptor.scopes.is_empty() {
                return Err(RegistryError::NoScope(descriptor.name.to_owned()));
            }
            if !seen.insert(descriptor.name) {
                return Err(RegistryError::Duplicate(descriptor.name.to_owned()));
            }
        }
        Ok(Self {
            descriptors,
            modules: BTreeSet::from(["core".to_owned()]),
        })
    }

    /// The same registry with `modules` switched on, besides those on.
    #[must_use]
    pub fn with_modules<'a>(mut self, modules: impl IntoIterator<Item = &'a str>) -> Self {
        self.modules.extend(modules.into_iter().map(str::to_owned));
        self
    }

    /// The same registry with `module` switched on or off. The core stays on.
    #[must_use]
    pub fn with_module(mut self, module: &str, on: bool) -> Self {
        if on {
            self.modules.insert(module.to_owned());
        } else if module != "core" {
            self.modules.remove(module);
        }
        self
    }

    /// Whether a module is on.
    pub fn module_on(&self, module: &str) -> bool {
        self.modules.contains(module)
    }

    /// A capability by name.
    pub fn get(&self, name: &str) -> Option<&CapabilityDescriptor> {
        self.descriptors
            .iter()
            .find(|descriptor| descriptor.name == name)
    }

    /// Every capability, in declaration order, including those of modules
    /// that are off.
    pub fn descriptors(&self) -> &[CapabilityDescriptor] {
        &self.descriptors
    }
}

/// How a principal is matched to grants.
fn subject(principal: &Principal) -> Option<GrantSubject> {
    match principal {
        Principal::User(user) => Some(GrantSubject::User(user.user_id)),
        Principal::Agent(agent) => Some(GrantSubject::Agent(agent.agent_id)),
        Principal::Operator | Principal::Worker => None,
    }
}

fn has_by_default(descriptor: &CapabilityDescriptor, principal: &Principal) -> bool {
    match principal {
        Principal::Worker => false,
        Principal::Agent(_) => descriptor.defaults.agent,
        Principal::User(user) if !user.admin => descriptor.defaults.member,
        Principal::Operator | Principal::User(_) => descriptor.defaults.operator,
    }
}

fn is_agent(principal: &Principal) -> bool {
    matches!(principal, Principal::Agent(_))
}

/// A snapshot of who holds what, to decide against.
#[derive(Clone, Copy, Debug)]
pub struct Access<'a> {
    registry: &'a Registry,
    grants: &'a [Grant],
    delegation: &'a [DelegationSetting],
    now: DateTime<Utc>,
}

impl<'a> Access<'a> {
    /// Decides against `grants` and `delegation` as of `now`.
    pub fn new(
        registry: &'a Registry,
        grants: &'a [Grant],
        delegation: &'a [DelegationSetting],
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            registry,
            grants,
            delegation,
            now,
        }
    }

    /// Decides with no grants: what each kind of caller has by default.
    pub fn defaults_only(registry: &'a Registry) -> Self {
        Self::new(registry, &[], &[], Utc::now())
    }

    fn live(&self, grant: &Grant) -> bool {
        grant.expires_at.is_none_or(|expires| expires > self.now)
    }

    fn grants_of<'b>(
        &'b self,
        principal: &Principal,
        capability: &'b str,
    ) -> impl Iterator<Item = &'b Grant> {
        let holder = subject(principal);
        self.grants.iter().filter(move |grant| {
            Some(grant.subject) == holder && grant.capability == capability && self.live(grant)
        })
    }

    /// Whether agents may ask for capabilities at the chain's target. The
    /// widest scope that sets it decides, and a narrower one can only turn it
    /// off.
    pub fn delegation_enabled(&self, at: &ScopeChain) -> bool {
        let mut enabled: Option<bool> = None;
        for scope in &at.0 {
            if let Some(setting) = self.delegation.iter().find(|setting| setting.scope == *scope) {
                enabled = match enabled {
                    None => Some(setting.enabled),
                    Some(current) => Some(current && setting.enabled),
                };
            }
        }
        enabled.unwrap_or(false)
    }

    /// May `who` use `capability` at the chain's target with the limits
    /// `wanted`? An empty `wanted` asks for no more than the capability
    /// without limits, so a grant with limits allows it only when it has none.
    pub fn decide(
        &self,
        who: &Principal,
        capability: &str,
        wanted: &Params,
        at: &ScopeChain,
    ) -> Decision {
        let Some(descriptor) = self.registry.get(capability) else {
            return Decision::deny(Provenance::Unknown, false);
        };
        if !self.registry.module_on(descriptor.module) {
            return Decision::deny(
                Provenance::ModuleOff {
                    module: descriptor.module.to_owned(),
                },
                false,
            );
        }
        let target = at.target().scope;
        if !descriptor.scopes.contains(&target) {
            return Decision::deny(Provenance::ScopeNotAllowed, false);
        }
        if has_by_default(descriptor, who) {
            return Decision::allow(Provenance::Default, Params::none());
        }
        let agent = is_agent(who);
        if agent && !descriptor.agent_grantable {
            return Decision::deny(Provenance::AgentCeiling, false);
        }
        let mut too_wide = false;
        for grant in self.grants_of(who, capability) {
            if !at.covers(&grant.scope) {
                continue;
            }
            if wanted.within(&grant.params) {
                return Decision::allow(Provenance::Grant { id: grant.id }, grant.params.clone());
            }
            too_wide = true;
        }
        if too_wide {
            return Decision::deny(Provenance::ParamsTooWide, false);
        }
        let requestable = agent && descriptor.requestable && self.delegation_enabled(at);
        Decision::deny(Provenance::NotGranted, requestable)
    }

    /// Whether the caller can use the capability somewhere, at the deployment
    /// or at any scope a live grant names. `GET /v1/me` lists these, so a
    /// client offers the operation and the API decides where.
    pub fn holds_somewhere(&self, who: &Principal, capability: &str) -> bool {
        let Some(descriptor) = self.registry.get(capability) else {
            return false;
        };
        if !self.registry.module_on(descriptor.module) {
            return false;
        }
        if has_by_default(descriptor, who) {
            return true;
        }
        if is_agent(who) && !descriptor.agent_grantable {
            return false;
        }
        self.grants_of(who, capability).next().is_some()
    }

    /// The names of the capabilities `who` holds somewhere, in declaration
    /// order.
    pub fn capabilities_of(&self, who: &Principal) -> Vec<String> {
        self.registry
            .descriptors()
            .iter()
            .filter(|descriptor| self.holds_somewhere(who, descriptor.name))
            .map(|descriptor| descriptor.name.to_owned())
            .collect()
    }

    fn check_grantable(
        &self,
        by: &Principal,
        descriptor: &CapabilityDescriptor,
        request: &GrantRequest,
        at: &ScopeChain,
    ) -> Result<(), Refusal> {
        if matches!(by, Principal::Agent(_) | Principal::Worker) {
            return Err(forbidden("an agent or the worker never grants anything"));
        }
        if !self.registry.module_on(descriptor.module) {
            return Err(invalid(format!(
                "the {} module is off in this deployment",
                descriptor.module
            )));
        }
        if !request.scope.is_well_formed() || at.target() != request.scope || !at.is_well_formed() {
            return Err(invalid("the scope is malformed"));
        }
        if !descriptor.scopes.contains(&request.scope.scope) {
            return Err(invalid(format!(
                "{} does not apply at the {} scope",
                descriptor.name, request.scope.scope
            )));
        }
        if let Some(unknown) = request
            .params
            .0
            .keys()
            .find(|name| !descriptor.params.contains(&name.as_str()))
        {
            return Err(invalid(format!(
                "{} has no limit named {unknown}",
                descriptor.name
            )));
        }
        let manage = self.decide(
            by,
            access_capability::ACCESS_MANAGE,
            &Params::none(),
            at,
        );
        if !manage.allowed {
            return Err(forbidden("granting needs io.magentos.access.manage here"));
        }
        let holds = self.decide(by, descriptor.name, &request.params, at);
        if !holds.allowed {
            return Err(Refusal::Escalation(format!(
                "you cannot grant {} here with these limits: you do not hold it that widely",
                descriptor.name
            )));
        }
        if matches!(request.subject, GrantSubject::Agent(_)) {
            if !descriptor.agent_grantable {
                return Err(forbidden(format!(
                    "{} is above every agent's ceiling",
                    descriptor.name
                )));
            }
            if let Some(missing) = descriptor
                .params
                .iter()
                .find(|name| !request.params.0.contains_key(**name))
            {
                return Err(invalid(format!(
                    "a grant to an agent names every limit, and {missing} is missing"
                )));
            }
            let limit = if descriptor.max_ttl_seconds == 0 {
                DEFAULT_GRANT_TTL_SECONDS
            } else {
                descriptor.max_ttl_seconds
            };
            match request.ttl_seconds {
                None => return Err(invalid("a grant to an agent must end")),
                Some(0) => return Err(invalid("ttl_seconds must be above zero")),
                Some(ttl) if ttl > limit => {
                    return Err(invalid(format!(
                        "a grant of {} lasts at most {limit} seconds",
                        descriptor.name
                    )));
                }
                Some(_) => {}
            }
        } else if request.ttl_seconds == Some(0) {
            return Err(invalid("ttl_seconds must be above zero"));
        }
        Ok(())
    }

    fn make_grant(
        &self,
        by: &Principal,
        request: &GrantRequest,
        at: &ScopeChain,
        id: Uuid,
        source: GrantSource,
    ) -> Result<Grant, Refusal> {
        let descriptor = self
            .registry
            .get(&request.capability)
            .ok_or_else(|| invalid(format!("{} is not a capability", request.capability)))?;
        self.check_grantable(by, descriptor, request, at)?;
        Ok(Grant {
            id,
            subject: request.subject,
            capability: request.capability.clone(),
            params: request.params.clone(),
            scope: request.scope,
            expires_at: request
                .ttl_seconds
                .map(|ttl| self.now + Duration::seconds(i64::try_from(ttl).unwrap_or(i64::MAX / 2))),
            granted_by: match by {
                Principal::User(user) => Some(user.user_id),
                _ => None,
            },
            source,
            granted_at: self.now,
        })
    }

    /// The grant `by` may make of `request`, with `at` the chain of its
    /// scope, or why not.
    pub fn grant(
        &self,
        by: &Principal,
        request: &GrantRequest,
        at: &ScopeChain,
        id: Uuid,
    ) -> Result<Grant, Refusal> {
        self.make_grant(by, request, at, id, GrantSource::Manual)
    }

    /// Whether `by` may revoke `grant`: they hold `access.manage` at its
    /// scope.
    pub fn may_revoke(&self, by: &Principal, grant: &Grant, at: &ScopeChain) -> Result<(), Refusal> {
        if at.target() != grant.scope {
            return Err(invalid("the scope is malformed"));
        }
        if self
            .decide(by, access_capability::ACCESS_MANAGE, &Params::none(), at)
            .allowed
        {
            Ok(())
        } else {
            Err(forbidden("revoking needs io.magentos.access.manage here"))
        }
    }

    /// The request an agent may make, with `pending` of its requests still
    /// waiting and `at` the chain of its scope, or why not.
    pub fn request(
        &self,
        agent: &Principal,
        request: &CapabilityRequest,
        scope: ScopeRef,
        at: &ScopeChain,
        pending: usize,
        id: Uuid,
    ) -> Result<AccessRequest, Refusal> {
        let Principal::Agent(principal) = agent else {
            return Err(forbidden("only an agent asks for a capability"));
        };
        let ask = self.decide(
            agent,
            access_capability::ACCESS_REQUEST,
            &Params::none(),
            at,
        );
        if !ask.allowed {
            return Err(forbidden("this agent may not make requests"));
        }
        let reason = request.reason.trim();
        if reason.is_empty() || reason.chars().count() > MAX_REQUEST_REASON {
            return Err(invalid(format!(
                "reason must be between 1 and {MAX_REQUEST_REASON} characters"
            )));
        }
        let descriptor = self
            .registry
            .get(&request.capability)
            .filter(|descriptor| self.registry.module_on(descriptor.module))
            .ok_or_else(|| invalid(format!("{} is not a capability", request.capability)))?;
        if !descriptor.requestable {
            return Err(forbidden(format!(
                "{} cannot be requested; a person grants it",
                descriptor.name
            )));
        }
        if !scope.is_well_formed() || at.target() != scope || !at.is_well_formed() {
            return Err(invalid("the scope is malformed"));
        }
        if !descriptor.scopes.contains(&scope.scope) {
            return Err(invalid(format!(
                "{} does not apply at the {} scope",
                descriptor.name, scope.scope
            )));
        }
        if let Some(unknown) = request
            .params
            .0
            .keys()
            .find(|name| !descriptor.params.contains(&name.as_str()))
        {
            return Err(invalid(format!(
                "{} has no limit named {unknown}",
                descriptor.name
            )));
        }
        if let Some(missing) = descriptor
            .params
            .iter()
            .find(|name| !request.params.0.contains_key(**name))
        {
            return Err(invalid(format!("the request must name {missing}")));
        }
        if !self.delegation_enabled(at) {
            return Err(forbidden("agents may not make requests here"));
        }
        if self
            .decide(agent, descriptor.name, &request.params, at)
            .allowed
        {
            return Err(Refusal::Conflict(format!(
                "this agent already holds {}",
                descriptor.name
            )));
        }
        if pending >= MAX_PENDING_REQUESTS_PER_AGENT {
            return Err(Refusal::Conflict(format!(
                "this agent has {MAX_PENDING_REQUESTS_PER_AGENT} requests waiting"
            )));
        }
        Ok(AccessRequest {
            id,
            agent_id: principal.agent_id,
            capability: request.capability.clone(),
            params: request.params.clone(),
            scope,
            reason: reason.to_owned(),
            task_id: request.task_id,
            status: RequestStatus::Pending,
            requested_at: self.now,
            answered_by: None,
            answered_at: None,
            grant_id: None,
        })
    }

    /// Whether a pending request has waited too long.
    pub fn request_expired(&self, request: &AccessRequest) -> bool {
        request.status == RequestStatus::Pending
            && request.requested_at + Duration::seconds(REQUEST_EXPIRY_SECONDS) <= self.now
    }

    /// What answering `request` as `answer` does: its new status and, for an
    /// approval, the grant to store with `grant_id`. `at` is the chain of the
    /// request's scope.
    pub fn answer(
        &self,
        by: &Principal,
        request: &AccessRequest,
        answer: &RequestAnswer,
        at: &ScopeChain,
        grant_id: Uuid,
    ) -> Result<Answered, Refusal> {
        if request.status != RequestStatus::Pending {
            return Err(Refusal::Conflict(format!(
                "the request is already {}",
                request.status.as_str()
            )));
        }
        if self.request_expired(request) {
            return Err(Refusal::Conflict("the request has expired".into()));
        }
        if matches!(by, Principal::Agent(_) | Principal::Worker) {
            return Err(forbidden("only a person answers a request"));
        }
        if !self
            .decide(by, access_capability::ACCESS_MANAGE, &Params::none(), at)
            .allowed
        {
            return Err(forbidden("answering needs io.magentos.access.manage here"));
        }
        let (params, ttl_seconds) = match answer {
            RequestAnswer::Deny => {
                return Ok(Answered {
                    status: RequestStatus::Denied,
                    grant: None,
                });
            }
            RequestAnswer::Approve { ttl_seconds } => (request.params.clone(), *ttl_seconds),
            RequestAnswer::Narrow {
                params,
                ttl_seconds,
            } => {
                if !params.within(&request.params) {
                    return Err(Refusal::Escalation(
                        "a narrowed answer may not allow more than the request asked".into(),
                    ));
                }
                (params.clone(), *ttl_seconds)
            }
        };
        let descriptor = self
            .registry
            .get(&request.capability)
            .ok_or_else(|| invalid(format!("{} is not a capability", request.capability)))?;
        let limit = if descriptor.max_ttl_seconds == 0 {
            DEFAULT_GRANT_TTL_SECONDS
        } else {
            descriptor.max_ttl_seconds
        };
        let grant = self.make_grant(
            by,
            &GrantRequest {
                subject: GrantSubject::Agent(request.agent_id),
                capability: request.capability.clone(),
                params,
                scope: request.scope,
                ttl_seconds: Some(ttl_seconds.unwrap_or(limit)),
            },
            at,
            grant_id,
            GrantSource::Request(request.id),
        )?;
        Ok(Answered {
            status: RequestStatus::Approved,
            grant: Some(grant),
        })
    }
}

/// What answering a request decided.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answered {
    /// The request's new status.
    pub status: RequestStatus,
    /// The grant to store, for an approval.
    pub grant: Option<Grant>,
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
            Self::Reviewer => &[magentos_contracts::capability::CHANGE_REVIEW],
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

/// The scope chain of a resource: the deployment, then each parent that is
/// given, widest first, ending with the resource itself.
pub fn chain_of(
    organization: Option<Uuid>,
    project: Option<Uuid>,
    repository: Option<Uuid>,
) -> ScopeChain {
    let mut scopes = vec![ScopeRef::DEPLOYMENT];
    if let Some(id) = organization {
        scopes.push(ScopeRef::organization(id));
    }
    if let Some(id) = project {
        scopes.push(ScopeRef::project(id));
    }
    if let Some(id) = repository {
        scopes.push(ScopeRef::repository(id));
    }
    ScopeChain(scopes)
}
