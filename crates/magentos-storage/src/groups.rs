//! Nested groups and their user memberships.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    CreateGroupRequest, DeleteResourceResponse, GroupId, GroupMemberResponse, GroupResponse, Mrn,
    OrganizationId, ResourceKind, UserId, UserResponse,
};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store, USER_COLUMNS, UserRow,
    command::{Audited, Executed, NewEvent, request_hash},
    list_limit,
};

const GROUP_CREATE_SCOPE: &str = "groups.create";
const GROUP_DELETE_SCOPE: &str = "groups.delete";
const GROUP_MEMBER_ADD_SCOPE: &str = "groups.members.add";
const GROUP_MEMBER_REMOVE_SCOPE: &str = "groups.members.remove";

impl Store {
    /// Creates a group, nested under `parent_group_id` when one is supplied.
    ///
    /// The parent must belong to the same organization. Names are unique among
    /// siblings, and the parent is fixed for the life of the group.
    pub async fn create_group(
        &self,
        request: CreateGroupRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<GroupResponse, StorageError> {
        let hash = request_hash(GROUP_CREATE_SCOPE, &request)?;
        self.run_command(
            GROUP_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let organization_id = request.organization_id.0;
                let organization_exists = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM organizations WHERE id=$1 FOR KEY SHARE)",
                )
                .bind(organization_id)
                .fetch_one(&mut **transaction)
                .await?;
                if !organization_exists {
                    return Err(StorageError::OrganizationNotFound);
                }
                if let Some(parent) = request.parent_group_id {
                    let parent_exists = sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(
                             SELECT 1 FROM groups
                             WHERE id=$1 AND organization_id=$2 FOR KEY SHARE
                         )",
                    )
                    .bind(parent.0)
                    .bind(organization_id)
                    .fetch_one(&mut **transaction)
                    .await?;
                    if !parent_exists {
                        return Err(StorageError::GroupNotFound);
                    }
                }
                let row = sqlx::query_as::<_, GroupRow>(
                    "INSERT INTO groups (id, organization_id, parent_group_id, name)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT DO NOTHING
                     RETURNING id, organization_id, parent_group_id, name, created_at",
                )
                .bind(Uuid::new_v4())
                .bind(organization_id)
                .bind(request.parent_group_id.map(|id| id.0))
                .bind(&request.name)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::GroupNameTaken)?;
                let response = GroupResponse::from(row);
                let event = NewEvent::new(
                    "group",
                    response.id.0,
                    "io.magentos.group.created.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Returns a group by its stable identifier.
    pub async fn get_group(&self, group_id: GroupId) -> Result<GroupResponse, StorageError> {
        sqlx::query_as::<_, GroupRow>(
            "SELECT id, organization_id, parent_group_id, name, created_at
             FROM groups WHERE id=$1",
        )
        .bind(group_id.0)
        .fetch_optional(&self.pool)
        .await?
        .map(GroupResponse::from)
        .ok_or(StorageError::GroupNotFound)
    }

    /// Lists groups oldest first, optionally filtered by organization, direct
    /// parent, or direct member.
    pub async fn list_groups(
        &self,
        organization_id: Option<OrganizationId>,
        parent_group_id: Option<GroupId>,
        user_id: Option<UserId>,
        limit: Option<u32>,
    ) -> Result<Vec<GroupResponse>, StorageError> {
        let rows = sqlx::query_as::<_, GroupRow>(
            "SELECT id, organization_id, parent_group_id, name, created_at
             FROM groups
             WHERE ($1::uuid IS NULL OR organization_id = $1)
               AND ($2::uuid IS NULL OR parent_group_id = $2)
               AND ($3::uuid IS NULL OR EXISTS (
                   SELECT 1 FROM group_members member
                   WHERE member.group_id = groups.id AND member.user_id = $3
               ))
             ORDER BY created_at, id
             LIMIT $4",
        )
        .bind(organization_id.map(|id| id.0))
        .bind(parent_group_id.map(|id| id.0))
        .bind(user_id.map(|id| id.0))
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(GroupResponse::from).collect())
    }

    /// Adds a user to a group; adding an existing member changes nothing.
    pub async fn add_group_member(
        &self,
        group_id: GroupId,
        user_id: UserId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<GroupMemberResponse, StorageError> {
        let hash = request_hash(GROUP_MEMBER_ADD_SCOPE, &(group_id, user_id))?;
        self.run_command(
            GROUP_MEMBER_ADD_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_group(transaction, group_id).await?;
                let user_exists = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE id=$1 FOR KEY SHARE)",
                )
                .bind(user_id.0)
                .fetch_one(&mut **transaction)
                .await?;
                if !user_exists {
                    return Err(StorageError::UserNotFound);
                }
                let inserted = sqlx::query_as::<_, GroupMemberRow>(
                    "INSERT INTO group_members (group_id, user_id) VALUES ($1, $2)
                     ON CONFLICT DO NOTHING
                     RETURNING group_id, user_id, created_at",
                )
                .bind(group_id.0)
                .bind(user_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                let Some(row) = inserted else {
                    let row = sqlx::query_as::<_, GroupMemberRow>(
                        "SELECT group_id, user_id, created_at FROM group_members
                         WHERE group_id=$1 AND user_id=$2",
                    )
                    .bind(group_id.0)
                    .bind(user_id.0)
                    .fetch_one(&mut **transaction)
                    .await?;
                    return Ok(Executed {
                        response: GroupMemberResponse::from(row),
                        events: Vec::new(),
                    });
                };
                let response = GroupMemberResponse::from(row);
                let event = NewEvent::new(
                    "group",
                    group_id.0,
                    "io.magentos.group.member_added.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Removes a user's direct membership of a group.
    pub async fn remove_group_member(
        &self,
        group_id: GroupId,
        user_id: UserId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<GroupMemberResponse, StorageError> {
        let hash = request_hash(GROUP_MEMBER_REMOVE_SCOPE, &(group_id, user_id))?;
        self.run_command(
            GROUP_MEMBER_REMOVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_group(transaction, group_id).await?;
                let row = sqlx::query_as::<_, GroupMemberRow>(
                    "DELETE FROM group_members WHERE group_id=$1 AND user_id=$2
                     RETURNING group_id, user_id, created_at",
                )
                .bind(group_id.0)
                .bind(user_id.0)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::GroupMemberNotFound)?;
                let response = GroupMemberResponse::from(row);
                let event = NewEvent::new(
                    "group",
                    group_id.0,
                    "io.magentos.group.member_removed.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Lists a group's users oldest first, each once, optionally including the
    /// members of every nested group.
    pub async fn list_group_members(
        &self,
        group_id: GroupId,
        include_descendants: bool,
        limit: Option<u32>,
    ) -> Result<Vec<UserResponse>, StorageError> {
        self.get_group(group_id).await?;
        let rows = sqlx::query_as::<_, UserRow>(&format!(
            "WITH RECURSIVE subtree AS (
                 SELECT $1::uuid AS id
                 UNION ALL
                 SELECT child.id FROM groups child
                 JOIN subtree ON child.parent_group_id = subtree.id
                 WHERE $2::boolean
             )
             SELECT {USER_COLUMNS}
             FROM users
             WHERE EXISTS (
                 SELECT 1 FROM group_members member
                 JOIN subtree ON subtree.id = member.group_id
                 WHERE member.user_id = users.id
             )
             ORDER BY created_at, id
             LIMIT $3"
        ))
        .bind(group_id.0)
        .bind(include_descendants)
        .bind(i64::from(list_limit(limit)))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(UserResponse::from).collect())
    }

    /// Deletes a group and, when forced, its nested groups and memberships.
    pub async fn delete_group(
        &self,
        id: GroupId,
        force: bool,
        key: &str,
    ) -> Result<DeleteResourceResponse, StorageError> {
        self.delete_resource(ResourceKind::Group, id.0, force, key, GROUP_DELETE_SCOPE)
            .await
    }
}

async fn lock_group(
    transaction: &mut Transaction<'_, Postgres>,
    group_id: GroupId,
) -> Result<(), StorageError> {
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM groups WHERE id=$1 FOR KEY SHARE)",
    )
    .bind(group_id.0)
    .fetch_one(&mut **transaction)
    .await?;
    if exists {
        Ok(())
    } else {
        Err(StorageError::GroupNotFound)
    }
}

#[derive(FromRow)]
pub(crate) struct GroupRow {
    id: Uuid,
    organization_id: Uuid,
    parent_group_id: Option<Uuid>,
    name: String,
    created_at: DateTime<Utc>,
}

impl From<GroupRow> for GroupResponse {
    fn from(row: GroupRow) -> Self {
        Self {
            id: GroupId(row.id),
            mrn: Mrn::new("group", row.id),
            organization_id: OrganizationId(row.organization_id),
            parent_group_id: row.parent_group_id.map(GroupId),
            name: row.name,
            created_at: row.created_at,
        }
    }
}

#[derive(FromRow)]
struct GroupMemberRow {
    group_id: Uuid,
    user_id: Uuid,
    created_at: DateTime<Utc>,
}

impl From<GroupMemberRow> for GroupMemberResponse {
    fn from(row: GroupMemberRow) -> Self {
        Self {
            group_id: GroupId(row.group_id),
            user_id: UserId(row.user_id),
            created_at: row.created_at,
        }
    }
}
