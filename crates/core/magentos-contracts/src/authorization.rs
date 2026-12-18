//! Roles: named sets of the permissions in [`capability`], which a person or
//! a group holds on an organization or a project (`docs/AUTHORIZATION.md`).
//!
//! The roles below are predefined: Magentos ships them and they cannot be
//! changed. Each role holds every permission of the roles under it, from
//! [`PredefinedRole::Viewer`] up to [`PredefinedRole::Owner`]. A custom role
//! is any set of the permissions in [`USER_PERMISSIONS`], defined for the
//! whole deployment ([`CreateRoleRequest`]).
//!
//! Agents hold no role: what an agent token may do is fixed, in
//! [`AGENT_PERMISSIONS`], because runners are untrusted.
//!
//! An agent a person registered is theirs: they hold [`PredefinedRole::Owner`]
//! on it. A role held anywhere else reaches it only through the permissions
//! that [`on_others_agent`] names, which no role below `admin` holds.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    AgentId, GroupId, OrganizationId, ProjectId, RoleBindingId, RoleId, UserId, ValidationError,
    capability,
};

/// Every permission a person can be given, in the order `GET /v1/me` lists
/// them.
pub const USER_PERMISSIONS: [&str; 27] = [
    capability::TASK_READ,
    capability::TASK_CREATE,
    capability::TASK_DELETE,
    capability::TASK_RELEASE_ANY,
    capability::CHANGE_READ,
    capability::CODE_READ,
    capability::CHANGE_REVIEW,
    capability::TAG_WRITE,
    capability::AGENT_MANAGE,
    capability::LOG_READ,
    capability::ATTEMPT_WATCH,
    capability::ATTEMPT_STEER,
    capability::AGENT_STOP,
    capability::AGENT_READ_ANY,
    capability::AGENT_STOP_ANY,
    capability::ATTEMPT_WATCH_ANY,
    capability::ATTEMPT_STEER_ANY,
    capability::EVENTS_EXPORT,
    capability::TASK_REQUEUE,
    capability::DELIVERY_MANAGE,
    capability::CATALOG_MANAGE,
    capability::CATALOG_READ,
    capability::SHELL_USE,
    capability::SECRET_MANAGE,
    capability::ENVIRONMENT_MANAGE,
    capability::DOCUMENT_MANAGE,
    capability::ROLE_MANAGE,
];

/// [`USER_PERMISSIONS`] as a TypeScript module, for the web console, which
/// cannot link this crate. Its tests write it to `web/src/gen/permissions.ts`.
pub fn permissions_typescript() -> String {
    let names: Vec<String> = USER_PERMISSIONS
        .iter()
        .map(|permission| format!("  \"{permission}\","))
        .collect();
    format!(
        "// Generated from magentos_contracts::USER_PERMISSIONS by `cargo test -p magentos-contracts`. Do not edit.\n\n\
         /** Every permission a person can be given, in the order `GET /v1/me` lists them. */\n\
         export const USER_PERMISSIONS: readonly string[] = [\n{}\n];\n",
        names.join("\n")
    )
}

/// What an agent token may do, wherever its project is: work the tasks it
/// leases. It is not a role and cannot be widened.
pub const AGENT_PERMISSIONS: [&str; 6] = [
    capability::TASK_READ,
    capability::TASK_LEASE,
    capability::TASK_RELEASE_OWN,
    capability::CHANGE_READ,
    capability::CHANGE_PROPOSE,
    capability::TASK_SECRETS,
];

const VIEWER: &[&str] = &[
    capability::TASK_READ,
    capability::CHANGE_READ,
    capability::CODE_READ,
    capability::CATALOG_READ,
];

const MEMBER: &[&str] = &[
    capability::ATTEMPT_WATCH,
    capability::ATTEMPT_STEER,
    capability::AGENT_STOP,
    capability::TASK_CREATE,
    capability::TAG_WRITE,
];

/// An administrator sees other people's agents and stops them, but reads
/// and steers their work only with a role that adds `attempt.watch_any` and
/// `attempt.steer_any`: no predefined role does.
const ADMIN: &[&str] = &[
    capability::AGENT_READ_ANY,
    capability::AGENT_STOP_ANY,
    capability::TASK_DELETE,
    capability::TASK_RELEASE_ANY,
    capability::TASK_REQUEUE,
    capability::CHANGE_REVIEW,
    capability::AGENT_MANAGE,
    capability::CATALOG_MANAGE,
    capability::SECRET_MANAGE,
    capability::ENVIRONMENT_MANAGE,
    capability::DOCUMENT_MANAGE,
    capability::LOG_READ,
    capability::EVENTS_EXPORT,
    capability::DELIVERY_MANAGE,
    capability::SHELL_USE,
];

/// The owner of a scope also gives and takes back roles there.
const OWNER: &[&str] = &[capability::ROLE_MANAGE];

/// A role Magentos ships.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum PredefinedRole {
    /// Reads tasks, changes, code, and the catalog.
    Viewer,
    /// A viewer who also creates tasks, tags them, and watches and steers
    /// the agents at work.
    Member,
    /// A member who also reviews changes, manages agents, secrets, and the
    /// catalog, and reads the change log.
    Admin,
    /// An admin who also gives and takes back roles. The owner of a project
    /// holds it there, and the person who registered an agent on that agent.
    Owner,
}

impl PredefinedRole {
    /// Every predefined role, from the narrowest.
    pub const ALL: [Self; 4] = [Self::Viewer, Self::Member, Self::Admin, Self::Owner];

    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Member => "member",
            Self::Admin => "admin",
            Self::Owner => "owner",
        }
    }

    /// The role stored as `value`.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == value)
    }

    /// Whether the role holds `permission`.
    pub fn allows(self, permission: &str) -> bool {
        let tiers: &[&[&str]] = match self {
            Self::Viewer => &[VIEWER],
            Self::Member => &[VIEWER, MEMBER],
            Self::Admin => &[VIEWER, MEMBER, ADMIN],
            Self::Owner => &[VIEWER, MEMBER, ADMIN, OWNER],
        };
        tiers.iter().any(|tier| tier.contains(&permission))
    }

    /// The role's permissions, in the order of [`USER_PERMISSIONS`].
    pub fn permissions(self) -> impl Iterator<Item = &'static str> {
        USER_PERMISSIONS
            .into_iter()
            .filter(move |permission| self.allows(permission))
    }
}

/// What a role held on a project, an organization, or the whole deployment
/// must allow to do `permission` with an agent someone else registered, or
/// `None` when no such role can: only the agent's owner can.
pub fn on_others_agent(permission: &str) -> Option<&'static str> {
    match permission {
        capability::ATTEMPT_WATCH => Some(capability::ATTEMPT_WATCH_ANY),
        capability::ATTEMPT_STEER => Some(capability::ATTEMPT_STEER_ANY),
        capability::AGENT_STOP => Some(capability::AGENT_STOP_ANY),
        _ => None,
    }
}

/// Whether a grant on an agent can allow `permission`: what concerns an
/// agent and its work, and giving roles on it.
pub fn concerns_agent(permission: &str) -> bool {
    on_others_agent(permission).is_some() || permission == capability::ROLE_MANAGE
}

/// The permission named `name`, if people can be given it.
pub fn user_permission(name: &str) -> Option<&'static str> {
    USER_PERMISSIONS
        .into_iter()
        .find(|permission| *permission == name)
}

/// The longest name of a custom role.
pub const MAX_ROLE_NAME: usize = 64;
/// The longest description of a custom role.
pub const MAX_ROLE_DESCRIPTION: usize = 500;

/// A role a binding gives: a predefined role by its name, or a custom role
/// by its identifier.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(untagged)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum RoleRef {
    /// A role Magentos ships, such as `"member"`.
    Predefined(PredefinedRole),
    /// A custom role.
    Custom(RoleId),
}

/// `GET /v1/roles`: a predefined or custom role and what it allows.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RoleResponse {
    /// How a binding names the role.
    pub role: RoleRef,
    /// The role's name: a predefined role's own, or the one it was given.
    pub name: String,
    /// What the role is for.
    pub description: String,
    /// The permissions it holds, in the order of [`USER_PERMISSIONS`].
    pub permissions: Vec<String>,
    /// Whether Magentos ships it, so it cannot be changed.
    pub predefined: bool,
    /// When a custom role was defined; absent for a predefined role.
    pub created_at: Option<DateTime<Utc>>,
}

/// Every role, predefined first, then custom roles by name.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListRolesResponse {
    /// The roles.
    pub roles: Vec<RoleResponse>,
}

/// `POST /v1/roles`: defines a custom role for the whole deployment.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateRoleRequest {
    /// Unique name: lower-case letters, digits, `-` and `_`, not the name of
    /// a predefined role.
    pub name: String,
    /// What the role is for.
    #[serde(default)]
    pub description: String,
    /// The permissions it holds: at least one, each of [`USER_PERMISSIONS`].
    pub permissions: Vec<String>,
}

/// `PATCH /v1/roles/{role_id}`: changes what is `Some`. New permissions
/// apply to every binding of the role at once.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UpdateRoleRequest {
    /// New name.
    pub name: Option<String>,
    /// New description.
    pub description: Option<String>,
    /// New permissions, replacing the old ones.
    pub permissions: Option<Vec<String>>,
}

/// `POST /v1/role-bindings`: gives `role` to one person or group on one
/// organization, project, or agent someone registered.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CreateRoleBindingRequest {
    /// The role given.
    pub role: RoleRef,
    /// The person who holds it; exactly one of `user_id` and `group_id`.
    pub user_id: Option<UserId>,
    /// The group whose members, and its subgroups' members, hold it.
    pub group_id: Option<GroupId>,
    /// The organization it applies to, and its projects; exactly one of
    /// `organization_id`, `project_id`, and `agent_id`.
    pub organization_id: Option<OrganizationId>,
    /// The project it applies to.
    pub project_id: Option<ProjectId>,
    /// The agent it applies to, and its work: only one someone registered.
    pub agent_id: Option<AgentId>,
}

/// A role binding.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RoleBindingResponse {
    /// Internal stable identifier.
    pub id: RoleBindingId,
    /// The role given.
    pub role: RoleRef,
    /// The role's name.
    pub role_name: String,
    /// The person who holds it, or `None` when a group does.
    pub user_id: Option<UserId>,
    /// The group that holds it.
    pub group_id: Option<GroupId>,
    /// The organization it applies to.
    pub organization_id: Option<OrganizationId>,
    /// The project it applies to.
    pub project_id: Option<ProjectId>,
    /// The agent it applies to.
    pub agent_id: Option<AgentId>,
    /// Who gave it, when a person did.
    pub created_by: Option<UserId>,
    /// When it was given.
    pub created_at: DateTime<Utc>,
}

/// Filters for `GET /v1/role-bindings`; each narrows the list.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListRoleBindingsQuery {
    /// Bindings to this person directly.
    pub user_id: Option<UserId>,
    /// Bindings to this group.
    pub group_id: Option<GroupId>,
    /// Bindings on this organization.
    pub organization_id: Option<OrganizationId>,
    /// Bindings on this project.
    pub project_id: Option<ProjectId>,
    /// Bindings on this agent.
    pub agent_id: Option<AgentId>,
    /// Bindings of this custom role.
    pub role_id: Option<RoleId>,
    /// Maximum number of bindings to return.
    pub limit: Option<u32>,
}

/// Role bindings, oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListRoleBindingsResponse {
    /// The bindings the caller may see.
    pub bindings: Vec<RoleBindingResponse>,
}

fn validate_role_name(name: &str) -> Result<(), ValidationError> {
    if name.is_empty()
        || name.len() > MAX_ROLE_NAME
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte))
    {
        return Err(ValidationError::InvalidRole(
            "a role name must be 1 to 64 lower-case letters, digits, `-` or `_`",
        ));
    }
    if PredefinedRole::parse(name).is_some() {
        return Err(ValidationError::InvalidRole(
            "a custom role cannot take the name of a predefined role",
        ));
    }
    Ok(())
}

fn validate_role_description(description: &str) -> Result<(), ValidationError> {
    if description.chars().count() > MAX_ROLE_DESCRIPTION
        || description.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(ValidationError::InvalidRole(
            "a role description must be at most 500 characters without control characters",
        ));
    }
    Ok(())
}

fn validate_role_permissions(permissions: &[String]) -> Result<(), ValidationError> {
    if permissions.is_empty() {
        return Err(ValidationError::InvalidRole(
            "a role must hold at least one permission",
        ));
    }
    for (index, permission) in permissions.iter().enumerate() {
        if user_permission(permission).is_none() {
            return Err(ValidationError::InvalidRole(
                "a role holds only permissions people can be given (see GET /v1/roles)",
            ));
        }
        if permissions[..index].contains(permission) {
            return Err(ValidationError::InvalidRole(
                "a role names each permission once",
            ));
        }
    }
    Ok(())
}

/// Verifies a [`CreateRoleRequest`].
pub fn validate_create_role(request: &CreateRoleRequest) -> Result<(), ValidationError> {
    validate_role_name(&request.name)?;
    validate_role_description(&request.description)?;
    validate_role_permissions(&request.permissions)
}

/// Verifies an [`UpdateRoleRequest`].
pub fn validate_update_role(request: &UpdateRoleRequest) -> Result<(), ValidationError> {
    if request.name.is_none() && request.description.is_none() && request.permissions.is_none() {
        return Err(ValidationError::InvalidRole(
            "name, description, or permissions is required",
        ));
    }
    if let Some(name) = &request.name {
        validate_role_name(name)?;
    }
    if let Some(description) = &request.description {
        validate_role_description(description)?;
    }
    if let Some(permissions) = &request.permissions {
        validate_role_permissions(permissions)?;
    }
    Ok(())
}

/// Verifies a [`CreateRoleBindingRequest`]: one subject and one scope.
pub fn validate_create_role_binding(
    request: &CreateRoleBindingRequest,
) -> Result<(), ValidationError> {
    if request.user_id.is_some() == request.group_id.is_some() {
        return Err(ValidationError::InvalidRole(
            "a role binding names exactly one of user_id and group_id",
        ));
    }
    let scopes = [
        request.organization_id.is_some(),
        request.project_id.is_some(),
        request.agent_id.is_some(),
    ];
    if scopes.into_iter().filter(|named| *named).count() != 1 {
        return Err(ValidationError::InvalidRole(
            "a role binding names exactly one of organization_id, project_id, and agent_id",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    /// Writes the permissions for the web console, which cannot link this
    /// crate. CI fails when the committed file differs from what this writes.
    #[test]
    fn export_permissions_for_the_web_console() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../web/src/gen/permissions.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, permissions_typescript()).unwrap();
    }

    #[test]
    fn the_exported_permissions_name_every_permission_once() {
        let typescript = permissions_typescript();
        for permission in USER_PERMISSIONS {
            assert_eq!(typescript.matches(&format!("\"{permission}\"")).count(), 1);
        }
    }

    #[test]
    fn a_role_is_named_by_its_name_or_its_identifier() {
        let member: RoleRef = serde_json::from_str("\"member\"").unwrap();
        assert_eq!(member, RoleRef::Predefined(PredefinedRole::Member));
        let id = Uuid::new_v4();
        let custom: RoleRef = serde_json::from_str(&format!("\"{id}\"")).unwrap();
        assert_eq!(custom, RoleRef::Custom(RoleId(id)));
        assert!(serde_json::from_str::<RoleRef>("\"root\"").is_err());
    }

    #[test]
    fn a_custom_role_names_known_permissions_once_under_a_name_of_its_own() {
        let role = |name: &str, permissions: &[&str]| CreateRoleRequest {
            name: name.to_owned(),
            description: String::new(),
            permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
        };
        assert_eq!(
            validate_create_role(&role("reviewer", &[capability::CHANGE_REVIEW])),
            Ok(())
        );
        for invalid in [
            role("reviewer", &[]),
            role("reviewer", &[capability::TASK_LEASE]),
            role("reviewer", &["io.magentos.everything"]),
            role(
                "reviewer",
                &[capability::CHANGE_REVIEW, capability::CHANGE_REVIEW],
            ),
            role("member", &[capability::CHANGE_REVIEW]),
            role("Reviewer", &[capability::CHANGE_REVIEW]),
            role("", &[capability::CHANGE_REVIEW]),
        ] {
            assert!(validate_create_role(&invalid).is_err(), "{invalid:?}");
        }
        assert!(validate_update_role(&UpdateRoleRequest::default()).is_err());
    }

    #[test]
    fn a_binding_names_one_subject_and_one_scope() {
        let id = Uuid::new_v4();
        let binding = CreateRoleBindingRequest {
            role: RoleRef::Predefined(PredefinedRole::Member),
            user_id: Some(UserId(id)),
            group_id: None,
            organization_id: None,
            project_id: Some(ProjectId(id)),
            agent_id: None,
        };
        assert_eq!(validate_create_role_binding(&binding), Ok(()));
        let mut two_subjects = binding.clone();
        two_subjects.group_id = Some(GroupId(id));
        assert!(validate_create_role_binding(&two_subjects).is_err());
        let mut two_scopes = binding.clone();
        two_scopes.agent_id = Some(AgentId(id));
        assert!(validate_create_role_binding(&two_scopes).is_err());
        let mut no_scope = binding;
        no_scope.project_id = None;
        assert!(validate_create_role_binding(&no_scope).is_err());
    }

    #[test]
    fn only_owners_give_roles() {
        assert!(PredefinedRole::Owner.allows(capability::ROLE_MANAGE));
        assert!(!PredefinedRole::Admin.allows(capability::ROLE_MANAGE));
        assert!(concerns_agent(capability::ROLE_MANAGE));
        assert!(!concerns_agent(capability::TASK_READ));
    }

    #[test]
    fn no_predefined_role_reads_or_steers_someone_elses_agent() {
        for role in PredefinedRole::ALL {
            assert!(!role.allows(capability::ATTEMPT_WATCH_ANY), "{role:?}");
            assert!(!role.allows(capability::ATTEMPT_STEER_ANY), "{role:?}");
        }
        assert!(PredefinedRole::Admin.allows(capability::AGENT_READ_ANY));
        assert!(PredefinedRole::Admin.allows(capability::AGENT_STOP_ANY));
        assert!(!PredefinedRole::Member.allows(capability::AGENT_STOP_ANY));
        for permission in USER_PERMISSIONS {
            if let Some(any) = on_others_agent(permission) {
                assert!(USER_PERMISSIONS.contains(&any), "{any}");
            }
        }
    }

    #[test]
    fn a_role_reads_back_what_it_stores() {
        for role in PredefinedRole::ALL {
            assert_eq!(PredefinedRole::parse(role.as_str()), Some(role));
            assert_eq!(
                serde_json::to_string(&role).unwrap(),
                format!("\"{}\"", role.as_str())
            );
        }
        assert_eq!(PredefinedRole::parse("root"), None);
    }

    #[test]
    fn each_role_holds_the_permissions_of_the_roles_under_it() {
        for pair in PredefinedRole::ALL.windows(2) {
            for permission in pair[0].permissions() {
                assert!(pair[1].allows(permission), "{:?} {permission}", pair[1]);
            }
        }
    }

    #[test]
    fn roles_hold_only_permissions_people_can_be_given() {
        for role in PredefinedRole::ALL {
            for tier in [VIEWER, MEMBER, ADMIN, OWNER] {
                for permission in tier {
                    assert!(USER_PERMISSIONS.contains(permission), "{permission}");
                }
            }
            assert!(!role.allows(capability::TASK_LEASE));
            assert!(!role.allows(capability::CHANGE_PROPOSE));
            assert!(!role.allows(capability::TASK_SECRETS));
        }
    }
}
