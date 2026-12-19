//! Who may do what, and where: the one decision behind the API's route policy,
//! its handlers' checks, the lists they filter, and `GET /v1/me`
//! (`docs/AUTHORIZATION.md`).
//!
//! A person's [`Grants`] are the roles they hold and where: on the whole
//! deployment, an organization, or a project. A role held on an organization
//! covers its projects. Grants only add: nothing takes a permission away, so a
//! refusal always means that no grant allows it, and an answer always names
//! the grant that gave it.
//!
//! An agent a person registered is theirs: they hold `owner` on it, and what
//! it does and is told is private. A role held on its project, its
//! organization, or the deployment reaches it only through the permission
//! [`on_others_agent`] names. An agent the operator registered belongs to no
//! one, and its work is its project's like any other resource there.
//!
//! A role is predefined or custom ([`Role`]). Whoever gives a role must hold
//! every permission it carries where they give it ([`Grants::may_give`]), so
//! giving roles never widens what the giver could do.

use std::sync::Arc;

use magentos_contracts::{
    AgentId, OrganizationId, PredefinedRole, ProjectId, RoleBindingId, RoleId, RoleRef,
    concerns_agent, on_others_agent,
};

/// A custom role: a named set of permissions defined for the deployment.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CustomRole {
    /// Its identifier.
    pub id: RoleId,
    /// The permissions it holds.
    pub permissions: Vec<&'static str>,
}

/// A role a grant gives.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Role {
    /// A role Magentos ships.
    Predefined(PredefinedRole),
    /// A custom role, shared by every grant of it.
    Custom(Arc<CustomRole>),
}

impl Role {
    /// Whether the role holds `permission`.
    pub fn allows(&self, permission: &str) -> bool {
        match self {
            Self::Predefined(role) => role.allows(permission),
            Self::Custom(role) => role.permissions.contains(&permission),
        }
    }

    /// The permissions it holds.
    pub fn permissions(&self) -> Vec<&'static str> {
        match self {
            Self::Predefined(role) => role.permissions().collect(),
            Self::Custom(role) => role.permissions.clone(),
        }
    }

    /// How a binding names it.
    pub fn reference(&self) -> RoleRef {
        match self {
            Self::Predefined(role) => RoleRef::Predefined(*role),
            Self::Custom(role) => RoleRef::Custom(role.id),
        }
    }
}

impl From<PredefinedRole> for Role {
    fn from(role: PredefinedRole) -> Self {
        Self::Predefined(role)
    }
}

/// Where a grant applies. Each variant is a level of the scope hierarchy
/// ([`magentos_contracts::Scope`]) with the typed id the decision needs.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GrantScope {
    /// The caller's tenant: today the whole deployment.
    Tenant,
    /// An organization and its projects.
    Organization(OrganizationId),
    /// One project.
    Project(ProjectId),
    /// One agent someone registered, and its work.
    Agent(AgentId),
}

/// Why a person holds a grant.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GrantSource {
    /// The operator token.
    Operator,
    /// The identity service names the person an administrator of the
    /// deployment.
    InstanceAdmin,
    /// Every person who signs in.
    Everyone,
    /// The person owns the project.
    ProjectOwner,
    /// The person registered the agent.
    AgentOwner,
    /// A role binding, to the person or to a group they belong to.
    Binding(RoleBindingId),
}

/// A role held on a scope.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Grant {
    /// The role.
    pub role: Role,
    /// Where it applies.
    pub scope: GrantScope,
    /// Why it is held.
    pub source: GrantSource,
}

/// Where a resource sits: its project, that project's organization when an
/// organization owns it, and the private agent it belongs to, if any.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Location {
    /// The organization that owns the resource's project, if any.
    pub organization: Option<OrganizationId>,
    /// The resource's project, if it has one.
    pub project: Option<ProjectId>,
    /// The agent someone registered that the resource is, or whose work it
    /// is; `None` for an agent no one owns and its work.
    pub agent: Option<AgentId>,
}

impl GrantScope {
    /// Whether a grant on this scope covers a resource at `location`.
    pub fn covers(self, location: Location) -> bool {
        match self {
            Self::Tenant => true,
            Self::Organization(organization) => location.organization == Some(organization),
            Self::Project(project) => location.project == Some(project),
            Self::Agent(agent) => location.agent == Some(agent),
        }
    }

    /// The level of the hierarchy it is a grant at.
    pub fn level(self) -> magentos_contracts::Scope {
        match self {
            Self::Tenant => magentos_contracts::Scope::Tenant,
            Self::Organization(_) => magentos_contracts::Scope::Organization,
            Self::Project(_) => magentos_contracts::Scope::Project,
            Self::Agent(_) => magentos_contracts::Scope::Agent,
        }
    }

    /// The scope as a reference of the hierarchy.
    pub fn reference(self) -> magentos_contracts::ScopeRef {
        match self {
            Self::Tenant => magentos_contracts::ScopeRef::TENANT,
            Self::Organization(id) => magentos_contracts::ScopeRef::organization(id.0),
            Self::Project(id) => magentos_contracts::ScopeRef::project(id.0),
            Self::Agent(id) => magentos_contracts::ScopeRef::agent(id.0),
        }
    }

    /// How wide the scope is: its level, so the widest sorts first.
    fn breadth(self) -> u8 {
        self.level() as u8
    }
}

impl Grant {
    /// Whether the role allows `permission` where it applies: on an agent,
    /// only what concerns an agent and its work, and giving roles on it.
    fn role_allows(&self, permission: &str) -> bool {
        match self.scope {
            GrantScope::Agent(_) => concerns_agent(permission) && self.role.allows(permission),
            GrantScope::Tenant | GrantScope::Organization(_) | GrantScope::Project(_) => {
                self.role.allows(permission)
            }
        }
    }

    /// Whether the grant allows `permission` on a resource at `location`: on
    /// someone else's agent, a grant on a wider scope must allow what
    /// [`on_others_agent`] names instead.
    pub fn allows(&self, permission: &str, location: Location) -> bool {
        if !self.scope.covers(location) {
            return false;
        }
        match (self.scope, location.agent) {
            (GrantScope::Agent(_), _) | (_, None) => self.role_allows(permission),
            (_, Some(_)) => on_others_agent(permission).is_some_and(|any| self.role.allows(any)),
        }
    }
}

/// Where a permission reaches, for filtering a list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reach {
    /// Every resource.
    Everywhere,
    /// The resources of these organizations and projects; nothing when both
    /// are empty.
    Within {
        /// Organizations whose projects are reached.
        organizations: Vec<OrganizationId>,
        /// Projects reached.
        projects: Vec<ProjectId>,
    },
}

impl Reach {
    /// Reaches nothing.
    pub fn nowhere() -> Self {
        Self::Within {
            organizations: Vec::new(),
            projects: Vec::new(),
        }
    }

    /// Whether a resource at `location` is reached.
    pub fn covers(&self, location: Location) -> bool {
        match self {
            Self::Everywhere => true,
            Self::Within {
                organizations,
                projects,
            } => {
                location
                    .organization
                    .is_some_and(|organization| organizations.contains(&organization))
                    || location
                        .project
                        .is_some_and(|project| projects.contains(&project))
            }
        }
    }

    /// Whether nothing is reached.
    pub fn is_nowhere(&self) -> bool {
        matches!(self, Self::Within { organizations, projects } if organizations.is_empty() && projects.is_empty())
    }
}

/// Where a permission reaches among agents and their work, for filtering a
/// list: the work of agents no one owns where one permission reaches, the
/// caller's own agents, and other people's where another permission reaches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentReach {
    /// Where agents no one owns, and their work, are reached.
    pub shared: Reach,
    /// The caller's own agents.
    pub own: Vec<AgentId>,
    /// Where other people's agents are reached.
    pub others: Reach,
}

impl AgentReach {
    /// Whether the work of `agent`, at `location`, is reached; `owned` says
    /// whether someone registered the agent.
    pub fn covers(&self, agent: AgentId, owned: bool, location: Location) -> bool {
        if owned {
            self.own.contains(&agent) || self.others.covers(location)
        } else {
            self.shared.covers(location)
        }
    }
}

/// The grants a caller holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Grants(Vec<Grant>);

impl Grants {
    /// Exactly `grants`.
    pub fn new(grants: Vec<Grant>) -> Self {
        Self(grants)
    }

    /// The operator token's: everything an owner may do, everywhere.
    pub fn operator() -> Self {
        Self(vec![Grant {
            role: Role::Predefined(PredefinedRole::Owner),
            scope: GrantScope::Tenant,
            source: GrantSource::Operator,
        }])
    }

    /// A person's: what everyone who signs in may do, administration of the
    /// deployment when the identity service says so, and `held`, the roles
    /// they hold on organizations and projects.
    pub fn person(administers: bool, held: Vec<Grant>) -> Self {
        let mut grants = vec![Grant {
            role: Role::Predefined(PredefinedRole::Viewer),
            scope: GrantScope::Tenant,
            source: GrantSource::Everyone,
        }];
        if administers {
            grants.push(Grant {
                role: Role::Predefined(PredefinedRole::Owner),
                scope: GrantScope::Tenant,
                source: GrantSource::InstanceAdmin,
            });
        }
        grants.extend(held);
        Self(grants)
    }

    /// Every grant.
    pub fn grants(&self) -> &[Grant] {
        &self.0
    }

    /// The grant that allows `permission` on a resource at `location`, if
    /// one does: the widest, so the reason given is the most general.
    pub fn allowing(&self, permission: &str, location: Location) -> Option<&Grant> {
        self.0
            .iter()
            .filter(|grant| grant.allows(permission, location))
            .min_by_key(|grant| grant.scope.breadth())
    }

    /// Whether `permission` is allowed on every resource that belongs to no
    /// one's agent. Someone else's agent asks for more: see
    /// [`Grants::allowing`].
    pub fn allows_everywhere(&self, permission: &str) -> bool {
        self.0
            .iter()
            .any(|grant| grant.scope == GrantScope::Tenant && grant.role.allows(permission))
    }

    /// Whether `permission` is allowed on at least one resource: on a scope,
    /// on one's own agent, or on someone else's agent through what
    /// [`on_others_agent`] names.
    pub fn allows_somewhere(&self, permission: &str) -> bool {
        let any = on_others_agent(permission);
        self.0.iter().any(|grant| {
            grant.role_allows(permission) || any.is_some_and(|any| grant.role_allows(any))
        })
    }

    /// Where `shared` reaches among agents no one owns and their work, and
    /// `others` among other people's agents. An agent the caller holds a
    /// role on is reached when that role allows `shared`, or, when `shared`
    /// does not concern agents (listing them), whatever the role.
    pub fn agent_reach(&self, shared: &str, others: &str) -> AgentReach {
        let mut own = Vec::new();
        for grant in &self.0 {
            if let GrantScope::Agent(agent) = grant.scope
                && (!concerns_agent(shared) || grant.role_allows(shared))
                && !own.contains(&agent)
            {
                own.push(agent);
            }
        }
        AgentReach {
            shared: self.reach(shared),
            own,
            others: self.reach(others),
        }
    }

    /// Whether the caller administers the whole deployment: the operator, or
    /// a person the identity service names an administrator.
    pub fn administers(&self) -> bool {
        self.0.iter().any(|grant| {
            matches!(
                grant.source,
                GrantSource::Operator | GrantSource::InstanceAdmin
            )
        })
    }

    /// Whether the caller may give `role` on a resource at `location`, or the
    /// first permission that stops them. They need `role.manage` there and
    /// every permission of the role, so that giving never widens what they
    /// could do; on an agent, only the permissions a grant on an agent can
    /// allow count. Whoever administers the deployment may give any role:
    /// it is how the permissions no predefined role holds are given at all.
    pub fn may_give(&self, role: &Role, location: Location) -> Result<(), &'static str> {
        let manage = magentos_contracts::capability::ROLE_MANAGE;
        if self.allowing(manage, location).is_none() {
            return Err(manage);
        }
        if self.administers() {
            return Ok(());
        }
        for permission in role.permissions() {
            let counts = location.agent.is_none() || concerns_agent(permission);
            if counts && self.allowing(permission, location).is_none() {
                return Err(permission);
            }
        }
        Ok(())
    }

    /// Where `permission` reaches among projects. Agent grants reach no
    /// project.
    pub fn reach(&self, permission: &str) -> Reach {
        if self.allows_everywhere(permission) {
            return Reach::Everywhere;
        }
        let mut organizations = Vec::new();
        let mut projects = Vec::new();
        for grant in self.0.iter().filter(|grant| grant.role.allows(permission)) {
            match grant.scope {
                GrantScope::Tenant | GrantScope::Agent(_) => {}
                GrantScope::Organization(organization)
                    if !organizations.contains(&organization) =>
                {
                    organizations.push(organization);
                }
                GrantScope::Project(project) if !projects.contains(&project) => {
                    projects.push(project)
                }
                GrantScope::Organization(_) | GrantScope::Project(_) => {}
            }
        }
        Reach::Within {
            organizations,
            projects,
        }
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::capability;
    use uuid::Uuid;

    use super::*;

    fn organization() -> OrganizationId {
        OrganizationId(Uuid::new_v4())
    }

    fn project() -> ProjectId {
        ProjectId(Uuid::new_v4())
    }

    fn held(role: PredefinedRole, scope: GrantScope) -> Grant {
        Grant {
            role: role.into(),
            scope,
            source: GrantSource::Binding(RoleBindingId(Uuid::new_v4())),
        }
    }

    fn at(organization: Option<OrganizationId>, project: ProjectId) -> Location {
        Location {
            organization,
            project: Some(project),
            agent: None,
        }
    }

    fn of_agent(project: ProjectId, agent: AgentId) -> Location {
        Location {
            organization: None,
            project: Some(project),
            agent: Some(agent),
        }
    }

    fn owner_of(agent: AgentId) -> Grant {
        Grant {
            role: PredefinedRole::Owner.into(),
            scope: GrantScope::Agent(agent),
            source: GrantSource::AgentOwner,
        }
    }

    #[test]
    fn an_agent_is_its_owners_alone() {
        let (mine, theirs, inside) = (AgentId(Uuid::new_v4()), AgentId(Uuid::new_v4()), project());
        let grants = Grants::person(
            false,
            vec![
                owner_of(mine),
                held(PredefinedRole::Member, GrantScope::Project(inside)),
            ],
        );

        for permission in [
            capability::ATTEMPT_WATCH,
            capability::ATTEMPT_STEER,
            capability::AGENT_STOP,
        ] {
            assert_eq!(
                grants
                    .allowing(permission, of_agent(inside, mine))
                    .map(|grant| grant.source),
                Some(GrantSource::AgentOwner),
                "{permission}"
            );
            assert!(
                grants
                    .allowing(permission, of_agent(inside, theirs))
                    .is_none(),
                "a member of the project does not reach someone else's agent: {permission}"
            );
            assert!(
                grants.allowing(permission, at(None, inside)).is_some(),
                "an agent no one owns is the project's: {permission}"
            );
        }
        assert!(
            grants
                .allowing(capability::TASK_DELETE, of_agent(project(), mine))
                .is_none(),
            "owning an agent gives nothing but the agent"
        );
        assert!(!grants.allows_somewhere(capability::AGENT_STOP_ANY));
    }

    #[test]
    fn a_project_owner_stops_other_peoples_agents_there_without_reading_them() {
        let (theirs, inside) = (AgentId(Uuid::new_v4()), project());
        let grants = Grants::person(
            false,
            vec![held(PredefinedRole::Owner, GrantScope::Project(inside))],
        );

        assert!(
            grants
                .allowing(capability::AGENT_STOP, of_agent(inside, theirs))
                .is_some()
        );
        assert!(
            grants
                .allowing(capability::AGENT_STOP, of_agent(project(), theirs))
                .is_none()
        );
        assert!(
            grants
                .allowing(capability::ATTEMPT_WATCH, of_agent(inside, theirs))
                .is_none()
        );
    }

    #[test]
    fn an_administrator_stops_other_peoples_agents_without_reading_them() {
        let (theirs, inside) = (AgentId(Uuid::new_v4()), project());
        for grants in [Grants::person(true, vec![]), Grants::operator()] {
            let location = of_agent(inside, theirs);

            assert!(grants.allowing(capability::AGENT_STOP, location).is_some());
            assert!(
                grants
                    .allowing(capability::ATTEMPT_WATCH, location)
                    .is_none()
            );
            assert!(
                grants
                    .allowing(capability::ATTEMPT_STEER, location)
                    .is_none()
            );
            let reach = grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY);
            assert!(reach.covers(theirs, true, location));
        }
    }

    #[test]
    fn a_member_sees_only_their_own_agents_and_those_no_one_owns() {
        let (mine, theirs, shared, inside) = (
            AgentId(Uuid::new_v4()),
            AgentId(Uuid::new_v4()),
            AgentId(Uuid::new_v4()),
            project(),
        );
        let grants = Grants::person(
            false,
            vec![
                owner_of(mine),
                held(PredefinedRole::Member, GrantScope::Project(inside)),
            ],
        );
        let reach = grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY);

        assert!(reach.covers(mine, true, of_agent(project(), mine)));
        assert!(!reach.covers(theirs, true, of_agent(inside, theirs)));
        assert!(reach.covers(shared, false, at(None, inside)));
        assert!(!reach.covers(shared, false, at(None, project())));
        assert!(grants.allows_somewhere(capability::AGENT_STOP));
        assert!(!grants.allows_somewhere(capability::AGENT_STOP_ANY));
        assert_eq!(
            grants.reach(capability::ATTEMPT_WATCH),
            Reach::Within {
                organizations: vec![],
                projects: vec![inside],
            }
        );
    }

    #[test]
    fn everyone_reads_everywhere_and_steers_nowhere() {
        let grants = Grants::person(false, vec![]);
        let anywhere = at(None, project());

        assert_eq!(
            grants
                .allowing(capability::TASK_READ, anywhere)
                .map(|grant| grant.source),
            Some(GrantSource::Everyone)
        );
        assert!(grants.allows_everywhere(capability::CATALOG_READ));
        assert!(
            grants
                .allowing(capability::ATTEMPT_STEER, anywhere)
                .is_none()
        );
        assert!(!grants.allows_somewhere(capability::ATTEMPT_STEER));
        assert!(grants.reach(capability::ATTEMPT_WATCH).is_nowhere());
    }

    #[test]
    fn an_administrator_and_the_operator_may_do_everything_people_may() {
        for grants in [Grants::person(true, vec![]), Grants::operator()] {
            for permission in PredefinedRole::Admin.permissions() {
                assert!(grants.allows_everywhere(permission), "{permission}");
            }
            assert_eq!(grants.reach(capability::ATTEMPT_WATCH), Reach::Everywhere);
            assert!(!grants.allows_somewhere(capability::TASK_LEASE));
        }
    }

    #[test]
    fn a_project_grant_covers_that_project_only() {
        let mine = project();
        let grants = Grants::person(
            false,
            vec![Grant {
                role: PredefinedRole::Owner.into(),
                scope: GrantScope::Project(mine),
                source: GrantSource::ProjectOwner,
            }],
        );

        assert!(
            grants
                .allowing(capability::ATTEMPT_STEER, at(None, mine))
                .is_some()
        );
        assert!(
            grants
                .allowing(capability::ATTEMPT_STEER, at(None, project()))
                .is_none()
        );
        assert!(grants.allows_somewhere(capability::ATTEMPT_STEER));
        assert!(!grants.allows_everywhere(capability::ATTEMPT_STEER));
        let reach = grants.reach(capability::ATTEMPT_WATCH);
        assert!(reach.covers(at(None, mine)));
        assert!(!reach.covers(at(None, project())));
    }

    #[test]
    fn an_organization_grant_covers_its_projects() {
        let team = organization();
        let grants = Grants::person(
            false,
            vec![held(PredefinedRole::Member, GrantScope::Organization(team))],
        );

        assert!(
            grants
                .allowing(capability::TASK_CREATE, at(Some(team), project()))
                .is_some()
        );
        assert!(
            grants
                .allowing(capability::TASK_CREATE, at(Some(organization()), project()))
                .is_none()
        );
        assert!(
            grants
                .allowing(capability::TASK_CREATE, at(None, project()))
                .is_none()
        );
        assert_eq!(
            grants.reach(capability::ATTEMPT_WATCH),
            Reach::Within {
                organizations: vec![team],
                projects: vec![],
            }
        );
    }

    #[test]
    fn a_role_allows_only_its_permissions() {
        let team = organization();
        let grants = Grants::person(
            false,
            vec![held(PredefinedRole::Member, GrantScope::Organization(team))],
        );

        assert!(
            grants
                .allowing(capability::CHANGE_REVIEW, at(Some(team), project()))
                .is_none()
        );
        assert!(!grants.allows_somewhere(capability::LOG_READ));
    }

    #[test]
    fn the_answer_names_the_widest_grant() {
        let team = organization();
        let inside = project();
        let grants = Grants::person(
            false,
            vec![
                held(PredefinedRole::Owner, GrantScope::Project(inside)),
                held(PredefinedRole::Admin, GrantScope::Organization(team)),
            ],
        );

        assert_eq!(
            grants
                .allowing(capability::ATTEMPT_WATCH, at(Some(team), inside))
                .map(|grant| grant.scope),
            Some(GrantScope::Organization(team))
        );
    }

    #[test]
    fn reach_lists_each_scope_once() {
        let inside = project();
        let grants = Grants::person(
            false,
            vec![
                held(PredefinedRole::Owner, GrantScope::Project(inside)),
                held(PredefinedRole::Member, GrantScope::Project(inside)),
            ],
        );

        assert_eq!(
            grants.reach(capability::ATTEMPT_WATCH),
            Reach::Within {
                organizations: vec![],
                projects: vec![inside],
            }
        );
    }

    fn custom(permissions: &[&'static str]) -> Role {
        Role::Custom(Arc::new(CustomRole {
            id: RoleId(Uuid::new_v4()),
            permissions: permissions.to_vec(),
        }))
    }

    fn holding(role: Role, scope: GrantScope) -> Grant {
        Grant {
            role,
            scope,
            source: GrantSource::Binding(RoleBindingId(Uuid::new_v4())),
        }
    }

    #[test]
    fn a_custom_role_allows_its_permissions_only() {
        let inside = project();
        let grants = Grants::person(
            false,
            vec![holding(
                custom(&[capability::CHANGE_REVIEW]),
                GrantScope::Project(inside),
            )],
        );

        assert!(
            grants
                .allowing(capability::CHANGE_REVIEW, at(None, inside))
                .is_some()
        );
        assert!(
            grants
                .allowing(capability::TASK_CREATE, at(None, inside))
                .is_none()
        );
        assert!(
            grants
                .allowing(capability::CHANGE_REVIEW, at(None, project()))
                .is_none()
        );
    }

    #[test]
    fn a_custom_role_can_read_other_peoples_agents_where_it_is_held() {
        let (theirs, inside) = (AgentId(Uuid::new_v4()), project());
        let grants = Grants::person(
            false,
            vec![holding(
                custom(&[capability::ATTEMPT_WATCH_ANY]),
                GrantScope::Project(inside),
            )],
        );

        assert!(
            grants
                .allowing(capability::ATTEMPT_WATCH, of_agent(inside, theirs))
                .is_some()
        );
        assert!(
            grants
                .allowing(capability::ATTEMPT_STEER, of_agent(inside, theirs))
                .is_none()
        );
    }

    #[test]
    fn an_owner_shares_their_agent_with_a_role_on_it() {
        let (shared, inside) = (AgentId(Uuid::new_v4()), project());
        let colleague = Grants::person(
            false,
            vec![holding(
                PredefinedRole::Member.into(),
                GrantScope::Agent(shared),
            )],
        );

        assert!(
            colleague
                .allowing(capability::ATTEMPT_WATCH, of_agent(inside, shared))
                .is_some()
        );
        assert!(
            colleague
                .allowing(capability::TASK_CREATE, of_agent(inside, shared))
                .is_none(),
            "a role on an agent gives nothing but the agent"
        );
        assert!(
            colleague
                .allowing(capability::ROLE_MANAGE, of_agent(inside, shared))
                .is_none(),
            "a member does not share it further"
        );
        let reach = colleague.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY);
        assert!(reach.covers(shared, true, of_agent(inside, shared)));
    }

    #[test]
    fn a_role_on_an_agent_lists_it_but_reaches_its_work_only_when_it_allows_it() {
        let (shared, inside) = (AgentId(Uuid::new_v4()), project());
        let grants = Grants::person(
            false,
            vec![holding(
                custom(&[capability::AGENT_STOP]),
                GrantScope::Agent(shared),
            )],
        );

        let work = grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY);
        assert!(!work.covers(shared, true, of_agent(inside, shared)));
        let agents = grants.agent_reach(capability::CATALOG_READ, capability::AGENT_READ_ANY);
        assert!(agents.covers(shared, true, of_agent(inside, shared)));
    }

    #[test]
    fn a_person_gives_only_what_they_hold_there() {
        let (inside, mine) = (project(), AgentId(Uuid::new_v4()));
        let owner = Grants::person(
            false,
            vec![
                held(PredefinedRole::Owner, GrantScope::Project(inside)),
                owner_of(mine),
            ],
        );

        assert_eq!(
            owner.may_give(&PredefinedRole::Owner.into(), at(None, inside)),
            Ok(())
        );
        assert_eq!(
            owner.may_give(&custom(&[capability::ATTEMPT_WATCH_ANY]), at(None, inside)),
            Err(capability::ATTEMPT_WATCH_ANY),
            "no one gives what no role of theirs holds"
        );
        assert_eq!(
            owner.may_give(&PredefinedRole::Member.into(), at(None, project())),
            Err(capability::ROLE_MANAGE)
        );
        assert_eq!(
            owner.may_give(&PredefinedRole::Viewer.into(), of_agent(inside, mine)),
            Ok(()),
            "on an agent, only what concerns it counts"
        );
        let theirs = AgentId(Uuid::new_v4());
        assert_eq!(
            owner.may_give(&PredefinedRole::Member.into(), of_agent(inside, theirs)),
            Err(capability::ROLE_MANAGE),
            "only an agent's owner shares it"
        );
        let member = Grants::person(
            false,
            vec![held(PredefinedRole::Member, GrantScope::Project(inside))],
        );
        assert_eq!(
            member.may_give(&PredefinedRole::Viewer.into(), at(None, inside)),
            Err(capability::ROLE_MANAGE)
        );
    }

    #[test]
    fn the_deployment_administrators_give_any_role_anywhere() {
        for grants in [Grants::person(true, vec![]), Grants::operator()] {
            assert_eq!(
                grants.may_give(
                    &custom(&[capability::ATTEMPT_WATCH_ANY]),
                    at(None, project())
                ),
                Ok(())
            );
        }
        assert!(!Grants::person(false, vec![]).administers());
    }
}
