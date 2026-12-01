//! Organising the catalog: renaming organisations, users, groups, and
//! connections, and moving projects, repositories, and groups.
//!
//! A move can leave references the new place may not use: a connection the
//! new owner cannot reach, a tracker link through such a connection, or a
//! dependency between two projects. A preview lists them; the move refuses
//! until the caller passes `force`, which detaches them. Some states block a
//! move outright, such as a leased task, whatever `force` says.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    GroupId, OrganizationId, ProjectId, ProjectOwner, ResourceKind, UserId, ValidationError,
    validate_required,
};

/// Longest name a renamed resource may take.
pub const MAX_NAME_LENGTH: usize = 200;

/// Request for giving a resource a new name.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenameRequest {
    /// The new name: not blank, at most 200 characters, no control characters.
    pub name: String,
}

/// Verifies a resource name.
pub fn validate_name(name: &str) -> Result<(), ValidationError> {
    validate_required("name", name)?;
    if name.chars().count() > MAX_NAME_LENGTH || name.chars().any(char::is_control) {
        return Err(ValidationError::InvalidName);
    }
    Ok(())
}

/// Request for moving a project to another direct owner.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MoveProjectRequest {
    /// The new owner.
    pub owner: ProjectOwner,
    /// Detach what the new owner may not use instead of refusing.
    #[serde(default)]
    pub force: bool,
}

/// Where a project would move, for a preview.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct MoveProjectQuery {
    /// Move it to this organisation.
    pub organization_id: Option<OrganizationId>,
    /// Move it to this user.
    pub user_id: Option<UserId>,
}

impl MoveProjectQuery {
    /// The owner named, if exactly one is.
    pub fn owner(&self) -> Result<ProjectOwner, ValidationError> {
        match (self.organization_id, self.user_id) {
            (Some(id), None) => Ok(ProjectOwner::Organization(id)),
            (None, Some(id)) => Ok(ProjectOwner::User(id)),
            _ => Err(ValidationError::Required("organization_id or user_id")),
        }
    }
}

/// Request for moving a repository, with its tasks, to another project.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MoveRepositoryRequest {
    /// The project it moves to.
    pub project_id: ProjectId,
    /// Detach what the new project may not use instead of refusing.
    #[serde(default)]
    pub force: bool,
}

/// Where a repository would move, for a preview.
#[derive(Debug, Deserialize, Serialize)]
pub struct MoveRepositoryQuery {
    pub project_id: ProjectId,
}

/// Request for moving a group under another parent of its organisation, or
/// to its top level.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MoveGroupRequest {
    /// The new parent; `null` moves it to the top level.
    pub parent_group_id: Option<GroupId>,
}

/// A reference a move removes because the new place may not use it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Detachment {
    /// The resource that loses the reference.
    pub resource: ResourceKind,
    pub id: Uuid,
    /// Its name or title.
    pub name: String,
    /// What it loses, such as `its connection github-alice`.
    pub loses: String,
}

/// What a move does: what blocks it, and what it detaches.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MoveReport {
    /// Why it cannot happen now, `force` or not.
    pub blockers: Vec<String>,
    /// What it removes; a move without `force` refuses while this is not empty.
    pub detached: Vec<Detachment>,
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{MoveProjectQuery, validate_name};
    use crate::{OrganizationId, ProjectOwner, UserId, ValidationError};

    #[test]
    fn a_name_is_printable_and_bounded() {
        assert!(validate_name("acme corp").is_ok());
        assert!(matches!(
            validate_name("  "),
            Err(ValidationError::Required(_))
        ));
        assert!(matches!(
            validate_name("line\nbreak"),
            Err(ValidationError::InvalidName)
        ));
        assert!(matches!(
            validate_name(&"a".repeat(201)),
            Err(ValidationError::InvalidName)
        ));
    }

    #[test]
    fn a_move_preview_names_exactly_one_owner() {
        let id = Uuid::nil();
        let query = |organization_id, user_id| MoveProjectQuery {
            organization_id,
            user_id,
        };

        assert_eq!(
            query(Some(OrganizationId(id)), None).owner(),
            Ok(ProjectOwner::Organization(OrganizationId(id)))
        );
        assert_eq!(
            query(None, Some(UserId(id))).owner(),
            Ok(ProjectOwner::User(UserId(id)))
        );
        assert!(query(None, None).owner().is_err());
        assert!(
            query(Some(OrganizationId(id)), Some(UserId(id)))
                .owner()
                .is_err()
        );
    }
}
