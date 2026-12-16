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
pub use magentos_contracts::Role;
use magentos_contracts::{
    ALWAYS_ON_MODULES, AccessRequest, BUILT_IN_CAPABILITIES, CapabilityDescriptor,
    CapabilityRequest, DEFAULT_GRANT_TTL_SECONDS, Decision, DelegationSetting, Grant, GrantRequest,
    GrantSource, GrantSubject, MAX_PENDING_REQUESTS_PER_AGENT, MAX_REQUEST_REASON, Params,
    Principal, Provenance, REQUEST_EXPIRY_SECONDS, RequestAnswer, RequestStatus, ScopeChain,
    ScopeRef, access_capability,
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
            if let Some(setting) = self
                .delegation
                .iter()
                .find(|setting| setting.scope == *scope)
            {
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
        let manage = self.decide(by, access_capability::ACCESS_MANAGE, &Params::none(), at);
        if !manage.allowed {
            return Err(forbidden("granting needs io.magentos.access.manage here"));
        }
        // The operator and administrators have authority over every
        // capability, including those no kind holds by default (the network,
        // any command), so they can hand them out. Anyone else grants only
        // what they hold themselves.
        let holds = by.administers()
            || self
                .decide(by, descriptor.name, &request.params, at)
                .allowed;
        if !holds {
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
            expires_at: request.ttl_seconds.map(|ttl| {
                self.now + Duration::seconds(i64::try_from(ttl).unwrap_or(i64::MAX / 2))
            }),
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
    pub fn may_revoke(
        &self,
        by: &Principal,
        grant: &Grant,
        at: &ScopeChain,
    ) -> Result<(), Refusal> {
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
        if !at.covers(&ScopeRef::project(principal.project_id.0)) {
            return Err(forbidden(
                "an agent asks only for its own project, or a repository of it",
            ));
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

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use magentos_contracts::{
        AccessRequest, AgentId, AgentPrincipal, CapabilityRequest, ParamValue, ProjectId, UserId,
        UserPrincipal, capability,
    };

    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn admin() -> Principal {
        Principal::User(UserPrincipal {
            user_id: UserId(Uuid::new_v4()),
            admin: true,
        })
    }

    fn member() -> Principal {
        Principal::User(UserPrincipal {
            user_id: UserId(Uuid::new_v4()),
            admin: false,
        })
    }

    fn agent(project: Uuid) -> Principal {
        Principal::Agent(AgentPrincipal {
            agent_id: AgentId(Uuid::new_v4()),
            project_id: ProjectId(project),
        })
    }

    fn hosts(names: &[&str]) -> Params {
        Params::with(
            "hosts",
            ParamValue::Set(names.iter().map(|name| (*name).to_owned()).collect()),
        )
    }

    fn grant_for(
        subject: GrantSubject,
        capability: &str,
        params: Params,
        scope: ScopeRef,
    ) -> Grant {
        Grant {
            id: Uuid::new_v4(),
            subject,
            capability: capability.to_owned(),
            params,
            scope,
            expires_at: Some(now() + Duration::hours(1)),
            granted_by: None,
            source: GrantSource::Manual,
            granted_at: now(),
        }
    }

    fn subject_of(principal: &Principal) -> GrantSubject {
        match principal {
            Principal::Agent(agent) => GrantSubject::Agent(agent.agent_id),
            Principal::User(user) => GrantSubject::User(user.user_id),
            _ => unreachable!("the test has no grant for this principal"),
        }
    }

    #[test]
    fn the_built_in_registry_is_valid_and_keeps_the_defaults_of_each_kind() {
        let registry = Registry::built_in();
        let access = Access::defaults_only(&registry);
        let project = Uuid::new_v4();

        let member_list = access.capabilities_of(&member());
        assert_eq!(
            member_list,
            [
                "io.magentos.task.read",
                "io.magentos.change.read",
                "io.magentos.code.read",
                "io.magentos.attempt.watch",
                "io.magentos.attempt.steer",
            ]
        );
        assert!(access.capabilities_of(&Principal::Worker).is_empty());
        let agent_list = access.capabilities_of(&agent(project));
        assert!(agent_list.contains(&capability::TASK_LEASE.to_owned()));
        assert!(agent_list.contains(&access_capability::EXEC_RUN.to_owned()));
        assert!(!agent_list.contains(&capability::SHELL_USE.to_owned()));
        assert!(!agent_list.contains(&access_capability::EXEC_NETWORK.to_owned()));
        assert!(
            access
                .capabilities_of(&admin())
                .contains(&access_capability::ACCESS_MANAGE.to_owned())
        );
    }

    #[test]
    fn a_registry_refuses_a_duplicate_a_foreign_name_and_a_capability_with_no_scope() {
        let mut twice = BUILT_IN_CAPABILITIES.to_vec();
        twice.push(BUILT_IN_CAPABILITIES[0]);
        assert!(matches!(
            Registry::new(twice),
            Err(RegistryError::Duplicate(_))
        ));

        let mut foreign = BUILT_IN_CAPABILITIES[0];
        foreign.name = "com.example.thing";
        assert!(matches!(
            Registry::new([foreign]),
            Err(RegistryError::Namespace(_))
        ));

        let mut nowhere = BUILT_IN_CAPABILITIES[0];
        nowhere.scopes = &[];
        assert!(matches!(
            Registry::new([nowhere]),
            Err(RegistryError::NoScope(_))
        ));
    }

    #[test]
    fn a_module_that_is_off_offers_nothing() {
        let off = Registry::built_in().with_module(MODULE_SHELL_FOR_TESTS, false);
        let on = Registry::built_in().with_module(MODULE_SHELL_FOR_TESTS, true);
        let who = admin();

        assert!(!Access::defaults_only(&off).holds_somewhere(&who, capability::SHELL_USE));
        assert!(Access::defaults_only(&on).holds_somewhere(&who, capability::SHELL_USE));
        let decision = Access::defaults_only(&off).decide(
            &who,
            capability::SHELL_USE,
            &Params::none(),
            &ScopeChain::deployment(),
        );
        assert!(matches!(decision.because, Provenance::ModuleOff { .. }));
    }
    const MODULE_SHELL_FOR_TESTS: &str = magentos_contracts::MODULE_SHELL;

    #[test]
    fn a_capability_applies_only_at_the_scopes_it_names() {
        let registry = Registry::built_in().with_module(MODULE_SHELL_FOR_TESTS, true);
        let access = Access::defaults_only(&registry);
        let project = chain_of(None, Some(Uuid::new_v4()), None);

        let decision = access.decide(&admin(), capability::SHELL_USE, &Params::none(), &project);
        assert!(!decision.allowed);
        assert_eq!(decision.because, Provenance::ScopeNotAllowed);
    }

    #[test]
    fn a_grant_reaches_its_scope_and_below_and_never_above_or_beside() {
        let registry = Registry::built_in();
        let (organization, project, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let who = agent(project);
        let grants = [grant_for(
            subject_of(&who),
            access_capability::EXEC_ANY,
            Params::none(),
            ScopeRef::project(project),
        )];
        let access = Access::new(&registry, &grants, &[], now());
        let ask = |chain: ScopeChain| {
            access
                .decide(&who, access_capability::EXEC_ANY, &Params::none(), &chain)
                .allowed
        };

        assert!(ask(chain_of(Some(organization), Some(project), None)));
        assert!(ask(chain_of(
            Some(organization),
            Some(project),
            Some(Uuid::new_v4())
        )));
        assert!(!ask(chain_of(Some(organization), None, None)), "above");
        assert!(
            !ask(chain_of(Some(organization), Some(other), None)),
            "beside"
        );
        assert!(!ask(ScopeChain::deployment()), "deployment is above");
    }

    #[test]
    fn a_grant_that_expired_or_names_narrower_limits_does_not_allow() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let who = agent(project);
        let chain = chain_of(None, Some(project), None);
        let mut lapsed = grant_for(
            subject_of(&who),
            access_capability::EXEC_NETWORK,
            hosts(&["pypi.org"]),
            ScopeRef::project(project),
        );
        lapsed.expires_at = Some(now() - Duration::seconds(1));
        let live = grant_for(
            subject_of(&who),
            access_capability::EXEC_NETWORK,
            hosts(&["pypi.org"]),
            ScopeRef::project(project),
        );

        let with_lapsed = [lapsed];
        let denied = Access::new(&registry, &with_lapsed, &[], now()).decide(
            &who,
            access_capability::EXEC_NETWORK,
            &hosts(&["pypi.org"]),
            &chain,
        );
        assert!(!denied.allowed);

        let with_live = [live];
        let access = Access::new(&registry, &with_live, &[], now());
        assert!(
            access
                .decide(
                    &who,
                    access_capability::EXEC_NETWORK,
                    &hosts(&["pypi.org"]),
                    &chain
                )
                .allowed
        );
        let wider = access.decide(
            &who,
            access_capability::EXEC_NETWORK,
            &hosts(&["pypi.org", "evil.example"]),
            &chain,
        );
        assert!(!wider.allowed);
        assert_eq!(wider.because, Provenance::ParamsTooWide);
    }

    #[test]
    fn an_agent_never_holds_what_is_above_its_ceiling_even_with_a_grant() {
        let registry = Registry::built_in().with_module(MODULE_SHELL_FOR_TESTS, true);
        let project = Uuid::new_v4();
        let who = agent(project);
        let grants = [grant_for(
            subject_of(&who),
            capability::SHELL_USE,
            Params::none(),
            ScopeRef::DEPLOYMENT,
        )];
        let access = Access::new(&registry, &grants, &[], now());

        let _ = project;
        let decision = access.decide(
            &who,
            capability::SHELL_USE,
            &Params::none(),
            &ScopeChain::deployment(),
        );
        assert!(!decision.allowed);
        assert_eq!(decision.because, Provenance::AgentCeiling);
        assert!(!access.holds_somewhere(&who, capability::SHELL_USE));
    }

    #[test]
    fn delegation_is_decided_by_the_widest_scope_and_a_narrower_one_can_only_turn_it_off() {
        let registry = Registry::built_in();
        let (organization, project) = (Uuid::new_v4(), Uuid::new_v4());
        let chain = chain_of(Some(organization), Some(project), None);
        let setting = |scope, enabled| DelegationSetting { scope, enabled };
        let ask = |settings: &[DelegationSetting]| {
            Access::new(&registry, &[], settings, now()).delegation_enabled(&chain)
        };

        assert!(!ask(&[]), "off until a scope turns it on");
        assert!(ask(&[setting(ScopeRef::organization(organization), true)]));
        assert!(!ask(&[
            setting(ScopeRef::organization(organization), true),
            setting(ScopeRef::project(project), false),
        ]));
        assert!(
            !ask(&[
                setting(ScopeRef::organization(organization), false),
                setting(ScopeRef::project(project), true),
            ]),
            "a narrower scope cannot turn on what a wider one turned off"
        );
        assert!(ask(&[setting(ScopeRef::project(project), true)]));
    }

    #[test]
    fn a_denied_requestable_capability_tells_an_agent_it_may_ask_only_when_requests_are_on() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let who = agent(project);
        let chain = chain_of(None, Some(project), None);
        let on = [DelegationSetting {
            scope: ScopeRef::DEPLOYMENT,
            enabled: true,
        }];

        let off = Access::new(&registry, &[], &[], now()).decide(
            &who,
            access_capability::EXEC_NETWORK,
            &hosts(&["pypi.org"]),
            &chain,
        );
        let enabled = Access::new(&registry, &[], &on, now()).decide(
            &who,
            access_capability::EXEC_NETWORK,
            &hosts(&["pypi.org"]),
            &chain,
        );
        assert!(!off.requestable);
        assert!(enabled.requestable);
        let not_requestable = Access::new(&registry, &[], &on, now()).decide(
            &who,
            access_capability::KIT_MANAGE,
            &Params::none(),
            &chain,
        );
        assert!(!not_requestable.requestable);
    }

    fn grant_request(
        subject: GrantSubject,
        capability: &str,
        params: Params,
        ttl: Option<u64>,
        scope: ScopeRef,
    ) -> GrantRequest {
        GrantRequest {
            subject,
            capability: capability.to_owned(),
            params,
            scope,
            ttl_seconds: ttl,
        }
    }

    #[test]
    fn an_administrator_grants_and_an_agent_or_a_member_cannot() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let target = agent(project);
        let chain = chain_of(None, Some(project), None);
        let access = Access::defaults_only(&registry);
        let request = grant_request(
            subject_of(&target),
            access_capability::EXEC_NETWORK,
            hosts(&["pypi.org"]),
            Some(1800),
            ScopeRef::project(project),
        );

        let made = access
            .grant(&admin(), &request, &chain, Uuid::new_v4())
            .unwrap();
        assert_eq!(made.capability, access_capability::EXEC_NETWORK);
        assert!(made.expires_at.is_some());
        assert!(matches!(
            access.grant(&member(), &request, &chain, Uuid::new_v4()),
            Err(Refusal::Forbidden(_))
        ));
        assert!(matches!(
            access.grant(&target, &request, &chain, Uuid::new_v4()),
            Err(Refusal::Forbidden(_))
        ));
    }

    #[test]
    fn a_grant_to_an_agent_must_end_name_every_limit_and_stay_inside_the_ttl_cap() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let target = subject_of(&agent(project));
        let chain = chain_of(None, Some(project), None);
        let scope = ScopeRef::project(project);
        let access = Access::defaults_only(&registry);
        let who = admin();
        let try_grant = |capability: &str, params: Params, ttl: Option<u64>| {
            access.grant(
                &who,
                &grant_request(target, capability, params, ttl, scope),
                &chain,
                Uuid::new_v4(),
            )
        };

        assert!(matches!(
            try_grant(access_capability::EXEC_NETWORK, hosts(&["pypi.org"]), None),
            Err(Refusal::Invalid(_))
        ));
        assert!(
            matches!(
                try_grant(access_capability::EXEC_NETWORK, Params::none(), Some(60)),
                Err(Refusal::Invalid(_))
            ),
            "an unrestricted network grant is refused"
        );
        assert!(matches!(
            try_grant(
                access_capability::EXEC_NETWORK,
                hosts(&["pypi.org"]),
                Some(10 * 3600)
            ),
            Err(Refusal::Invalid(_))
        ));
        assert!(
            try_grant(
                access_capability::EXEC_NETWORK,
                hosts(&["pypi.org"]),
                Some(3600)
            )
            .is_ok()
        );
        assert!(matches!(
            try_grant(capability::SHELL_USE, Params::none(), Some(60)),
            Err(Refusal::Invalid(_) | Refusal::Forbidden(_))
        ));
        assert!(
            matches!(
                try_grant(access_capability::KIT_MANAGE, Params::none(), Some(60)),
                Err(Refusal::Forbidden(_))
            ),
            "kit.manage is above the agent ceiling"
        );
    }

    #[test]
    fn a_grant_never_gives_more_than_its_granter_holds() {
        let registry = Registry::built_in();
        let (project, other) = (Uuid::new_v4(), Uuid::new_v4());
        let granter = member();
        let manage = grant_for(
            subject_of(&granter),
            access_capability::ACCESS_MANAGE,
            Params::none(),
            ScopeRef::project(project),
        );
        let network = grant_for(
            subject_of(&granter),
            access_capability::EXEC_NETWORK,
            hosts(&["pypi.org"]),
            ScopeRef::project(project),
        );
        let held = [manage, network];
        let access = Access::new(&registry, &held, &[], now());
        let chain = chain_of(None, Some(project), None);
        let target = subject_of(&agent(project));
        let scope = ScopeRef::project(project);
        let ask = |params: Params, chain: &ScopeChain, scope: ScopeRef| {
            access.grant(
                &granter,
                &grant_request(
                    target,
                    access_capability::EXEC_NETWORK,
                    params,
                    Some(600),
                    scope,
                ),
                chain,
                Uuid::new_v4(),
            )
        };

        assert!(ask(hosts(&["pypi.org"]), &chain, scope).is_ok());
        assert!(
            matches!(
                ask(hosts(&["pypi.org", "crates.io"]), &chain, scope),
                Err(Refusal::Escalation(_))
            ),
            "wider limits"
        );
        let elsewhere = chain_of(None, Some(other), None);
        assert!(
            ask(hosts(&["pypi.org"]), &elsewhere, ScopeRef::project(other)).is_err(),
            "another project"
        );
        assert!(
            ask(
                hosts(&["pypi.org"]),
                &ScopeChain::deployment(),
                ScopeRef::DEPLOYMENT
            )
            .is_err(),
            "a wider scope than the granter's"
        );
    }

    fn requests_on() -> [DelegationSetting; 1] {
        [DelegationSetting {
            scope: ScopeRef::DEPLOYMENT,
            enabled: true,
        }]
    }

    fn ask_for(capability: &str, params: Params) -> CapabilityRequest {
        CapabilityRequest {
            capability: capability.to_owned(),
            params,
            reason: "pip install needs the index".to_owned(),
            task_id: None,
            scope: None,
        }
    }

    #[test]
    fn an_agent_asks_and_a_person_approves_a_grant_that_ends() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let who = agent(project);
        let scope = ScopeRef::project(project);
        let chain = chain_of(None, Some(project), None);
        let settings = requests_on();
        let access = Access::new(&registry, &[], &settings, now());

        let made: AccessRequest = access
            .request(
                &who,
                &ask_for(access_capability::EXEC_NETWORK, hosts(&["pypi.org"])),
                scope,
                &chain,
                0,
                Uuid::new_v4(),
            )
            .unwrap();
        assert_eq!(made.status, RequestStatus::Pending);

        let answered = access
            .answer(
                &admin(),
                &made,
                &RequestAnswer::Approve { ttl_seconds: None },
                &chain,
                Uuid::new_v4(),
            )
            .unwrap();
        let grant = answered.grant.unwrap();
        assert_eq!(answered.status, RequestStatus::Approved);
        assert_eq!(grant.source, GrantSource::Request(made.id));
        assert_eq!(grant.params, hosts(&["pypi.org"]));
        assert!(grant.expires_at.is_some());

        let holding = [grant];
        let allowed = Access::new(&registry, &holding, &settings, now()).decide(
            &who,
            access_capability::EXEC_NETWORK,
            &hosts(&["pypi.org"]),
            &chain,
        );
        assert!(allowed.allowed);
    }

    #[test]
    fn a_request_is_refused_when_it_should_be() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let who = agent(project);
        let scope = ScopeRef::project(project);
        let chain = chain_of(None, Some(project), None);
        let on = requests_on();
        let access = Access::new(&registry, &[], &on, now());
        let go = |access: &Access<'_>,
                  who: &Principal,
                  request: &CapabilityRequest,
                  scope: ScopeRef,
                  chain: &ScopeChain,
                  pending: usize| {
            access.request(who, request, scope, chain, pending, Uuid::new_v4())
        };
        let network = ask_for(access_capability::EXEC_NETWORK, hosts(&["pypi.org"]));

        assert!(
            matches!(
                go(
                    &Access::new(&registry, &[], &[], now()),
                    &who,
                    &network,
                    scope,
                    &chain,
                    0
                ),
                Err(Refusal::Forbidden(_))
            ),
            "requests are off"
        );
        assert!(
            matches!(
                go(&access, &admin(), &network, scope, &chain, 0),
                Err(Refusal::Forbidden(_))
            ),
            "only an agent asks"
        );
        assert!(
            matches!(
                go(
                    &access,
                    &who,
                    &ask_for(access_capability::KIT_MANAGE, Params::none()),
                    scope,
                    &chain,
                    0
                ),
                Err(Refusal::Forbidden(_))
            ),
            "not requestable"
        );
        assert!(
            matches!(
                go(
                    &access,
                    &who,
                    &ask_for(access_capability::EXEC_NETWORK, Params::none()),
                    scope,
                    &chain,
                    0
                ),
                Err(Refusal::Invalid(_))
            ),
            "names no hosts"
        );
        let mut silent = network.clone();
        silent.reason = "  ".to_owned();
        assert!(matches!(
            go(&access, &who, &silent, scope, &chain, 0),
            Err(Refusal::Invalid(_))
        ));
        assert!(matches!(
            go(
                &access,
                &who,
                &network,
                scope,
                &chain,
                MAX_PENDING_REQUESTS_PER_AGENT
            ),
            Err(Refusal::Conflict(_))
        ));
        let beside = Uuid::new_v4();
        assert!(
            matches!(
                go(
                    &access,
                    &who,
                    &network,
                    ScopeRef::project(beside),
                    &chain_of(None, Some(beside), None),
                    0
                ),
                Err(Refusal::Forbidden(_))
            ),
            "another project's scope"
        );
        assert!(
            matches!(
                go(
                    &access,
                    &who,
                    &ask_for(access_capability::EXEC_RUN, Params::none()),
                    scope,
                    &chain,
                    0
                ),
                Err(Refusal::Conflict(_))
            ),
            "an agent already holds exec.run"
        );
    }

    #[test]
    fn a_narrowed_answer_may_not_allow_more_than_was_asked() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let who = agent(project);
        let scope = ScopeRef::project(project);
        let chain = chain_of(None, Some(project), None);
        let on = requests_on();
        let access = Access::new(&registry, &[], &on, now());
        let made = access
            .request(
                &who,
                &ask_for(
                    access_capability::EXEC_NETWORK,
                    hosts(&["pypi.org", "crates.io"]),
                ),
                scope,
                &chain,
                0,
                Uuid::new_v4(),
            )
            .unwrap();

        let narrower = access
            .answer(
                &admin(),
                &made,
                &RequestAnswer::Narrow {
                    params: hosts(&["pypi.org"]),
                    ttl_seconds: Some(300),
                },
                &chain,
                Uuid::new_v4(),
            )
            .unwrap();
        assert_eq!(narrower.grant.unwrap().params, hosts(&["pypi.org"]));
        assert!(matches!(
            access.answer(
                &admin(),
                &made,
                &RequestAnswer::Narrow {
                    params: hosts(&["pypi.org", "evil.example"]),
                    ttl_seconds: None,
                },
                &chain,
                Uuid::new_v4(),
            ),
            Err(Refusal::Escalation(_))
        ));
        let denied = access
            .answer(
                &admin(),
                &made,
                &RequestAnswer::Deny,
                &chain,
                Uuid::new_v4(),
            )
            .unwrap();
        assert_eq!(denied.status, RequestStatus::Denied);
        assert!(denied.grant.is_none());
        assert!(
            matches!(
                access.answer(&who, &made, &RequestAnswer::Deny, &chain, Uuid::new_v4()),
                Err(Refusal::Forbidden(_))
            ),
            "an agent never answers"
        );
        assert!(matches!(
            access.answer(
                &member(),
                &made,
                &RequestAnswer::Deny,
                &chain,
                Uuid::new_v4()
            ),
            Err(Refusal::Forbidden(_))
        ));
    }

    #[test]
    fn a_request_settles_once_and_expires() {
        let registry = Registry::built_in();
        let project = Uuid::new_v4();
        let scope = ScopeRef::project(project);
        let chain = chain_of(None, Some(project), None);
        let on = requests_on();
        let access = Access::new(&registry, &[], &on, now());
        let mut made = access
            .request(
                &agent(project),
                &ask_for(access_capability::EXEC_NETWORK, hosts(&["pypi.org"])),
                scope,
                &chain,
                0,
                Uuid::new_v4(),
            )
            .unwrap();
        let later = Access::new(
            &registry,
            &[],
            &on,
            now() + Duration::seconds(REQUEST_EXPIRY_SECONDS + 1),
        );

        assert!(later.request_expired(&made));
        assert!(matches!(
            later.answer(
                &admin(),
                &made,
                &RequestAnswer::Deny,
                &chain,
                Uuid::new_v4()
            ),
            Err(Refusal::Conflict(_))
        ));
        made.status = RequestStatus::Approved;
        assert!(matches!(
            access.answer(
                &admin(),
                &made,
                &RequestAnswer::Deny,
                &chain,
                Uuid::new_v4()
            ),
            Err(Refusal::Conflict(_))
        ));
    }

    #[test]
    fn a_role_expands_to_ordinary_grants() {
        let target = GrantSubject::User(UserId(Uuid::new_v4()));
        let grants = Role::KitAuthor.grants(target, ScopeRef::DEPLOYMENT);

        assert_eq!(grants.len(), Role::KitAuthor.capabilities().len());
        assert!(grants.iter().all(|grant| grant.subject == target));
        assert_eq!(Role::parse("kit-author"), Some(Role::KitAuthor));
        assert_eq!(Role::parse("nobody"), None);
    }
}
