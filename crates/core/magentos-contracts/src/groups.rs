//! Group and membership contracts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{GroupId, Mrn, OrganizationId, UserId, UserResponse};

/// Request for creating a group inside an organization.
#[derive(Debug, Deserialize, Serialize)]
pub struct CreateGroupRequest {
    /// Organization that owns the group.
    pub organization_id: OrganizationId,
    /// Parent group in the same organization; omit for a top-level group.
    pub parent_group_id: Option<GroupId>,
    /// Human-readable group name, unique among its siblings.
    pub name: String,
}

/// Persisted group returned by the API.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GroupResponse {
    /// Internal stable identifier.
    pub id: GroupId,
    /// Canonical external resource name.
    pub mrn: Mrn,
    /// Organization that owns the group.
    pub organization_id: OrganizationId,
    /// Parent group, absent for a top-level group.
    pub parent_group_id: Option<GroupId>,
    /// Human-readable group name.
    pub name: String,
    /// Server-assigned creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Filters for listing groups.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListGroupsQuery {
    /// Restrict to one organization.
    pub organization_id: Option<OrganizationId>,
    /// Restrict to the direct children of this group.
    pub parent_group_id: Option<GroupId>,
    /// Restrict to groups this user directly belongs to.
    pub user_id: Option<UserId>,
    /// Maximum number of groups to return.
    pub limit: Option<u32>,
}

/// Groups matching a [`ListGroupsQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListGroupsResponse {
    /// Matching groups.
    pub groups: Vec<GroupResponse>,
}

/// One user's direct membership of a group.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GroupMemberResponse {
    /// Group the user belongs to.
    pub group_id: GroupId,
    /// Member user.
    pub user_id: UserId,
    /// Server-assigned time the membership began.
    pub created_at: DateTime<Utc>,
}

/// Filters for listing group members.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ListGroupMembersQuery {
    /// Also include the members of every nested group.
    #[serde(default)]
    pub include_descendants: bool,
    /// Maximum number of members to return.
    pub limit: Option<u32>,
}

/// Users matching a [`ListGroupMembersQuery`], oldest first.
#[derive(Debug, Deserialize, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListGroupMembersResponse {
    /// Matching users, each listed once.
    pub members: Vec<UserResponse>,
}
