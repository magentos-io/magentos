//! Custom roles and role bindings (`docs/AUTHORIZATION.md`).
//!
//! Storage keeps the rows and their integrity; whether a caller may give a
//! role is decided by `magentos_domain::authorization::Grants::may_give`
//! before a command runs.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentId, CreateRoleBindingRequest, CreateRoleRequest, GroupId, ListRoleBindingsQuery,
    OrganizationId, PredefinedRole, ProjectId, RoleBindingId, RoleBindingResponse, RoleId, RoleRef,
    RoleResponse, USER_PERMISSIONS, UpdateRoleRequest, UserId, user_permission,
    validate_create_role, validate_create_role_binding, validate_update_role,
};
use magentos_domain::authorization::{AgentReach, CustomRole, Location, Role};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    authorization::AgentReachParameters,
    catalog::unique_as,
    command::{Audited, Executed, NewEvent, request_hash},
    list_limit,
};

const ROLE_CREATE_SCOPE: &str = "roles.create";
const ROLE_UPDATE_SCOPE: &str = "roles.update";
const ROLE_DELETE_SCOPE: &str = "roles.delete";
const ROLE_BINDING_CREATE_SCOPE: &str = "role_bindings.create";
const ROLE_BINDING_DELETE_SCOPE: &str = "role_bindings.delete";

const ROLE_COLUMNS: &str = "id, name, description, permissions, created_at";
const BINDING_COLUMNS: &str = "binding.id, binding.role, binding.custom_role_id,
     custom.name AS custom_role_name, binding.user_id, binding.group_id,
     binding.organization_id, binding.project_id, binding.agent_id,
     binding.created_by, binding.created_at";

#[derive(FromRow)]
struct RoleRow {
    id: Uuid,
    name: String,
    description: String,
    permissions: Vec<String>,
    created_at: DateTime<Utc>,
}

impl From<RoleRow> for RoleResponse {
    fn from(row: RoleRow) -> Self {
        Self {
            role: RoleRef::Custom(RoleId(row.id)),
            name: row.name,
            description: row.description,
            permissions: row.permissions,
            predefined: false,
            created_at: Some(row.created_at),
        }
    }
}

#[derive(FromRow)]
struct BindingRow {
    id: Uuid,
    role: Option<String>,
    custom_role_id: Option<Uuid>,
    custom_role_name: Option<String>,
    user_id: Option<Uuid>,
    group_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    agent_id: Option<Uuid>,
    created_by: Option<Uuid>,
    created_at: DateTime<Utc>,
}

impl TryFrom<BindingRow> for RoleBindingResponse {
    type Error = StorageError;

    fn try_from(row: BindingRow) -> Result<Self, StorageError> {
        let (role, role_name) = match (row.role, row.custom_role_id, row.custom_role_name) {
            (Some(name), None, _) => {
                let role = PredefinedRole::parse(&name).ok_or(StorageError::InvalidRoleBinding)?;
                (RoleRef::Predefined(role), name)
            }
            (None, Some(id), Some(name)) => (RoleRef::Custom(RoleId(id)), name),
            _ => return Err(StorageError::InvalidRoleBinding),
        };
        Ok(Self {
            id: RoleBindingId(row.id),
            role,
            role_name,
            user_id: row.user_id.map(UserId),
            group_id: row.group_id.map(GroupId),
            organization_id: row.organization_id.map(OrganizationId),
            project_id: row.project_id.map(ProjectId),
            agent_id: row.agent_id.map(AgentId),
            created_by: row.created_by.map(UserId),
            created_at: row.created_at,
        })
    }
}

/// The predefined roles, as `GET /v1/roles` lists them.
fn predefined_roles() -> impl Iterator<Item = RoleResponse> {
    PredefinedRole::ALL.into_iter().map(|role| RoleResponse {
        role: RoleRef::Predefined(role),
        name: role.as_str().to_owned(),
        description: match role {
            PredefinedRole::Viewer => "Reads tasks, changes, code, and the catalog.",
            PredefinedRole::Member => {
                "A viewer who also creates and tags tasks, and watches, steers, and stops the agents at work."
            }
            PredefinedRole::Admin => {
                "A member who also reviews changes, manages agents, secrets, and the catalog, and reads the change log."
            }
            PredefinedRole::Owner => "An admin who also gives and takes back roles.",
        }
        .to_owned(),
        permissions: role.permissions().map(str::to_owned).collect(),
        predefined: true,
        created_at: None,
    })
}

/// `permissions` in the order of `USER_PERMISSIONS`, as they are stored.
fn canonical(permissions: &[String]) -> Vec<String> {
    USER_PERMISSIONS
        .into_iter()
        .filter(|permission| permissions.iter().any(|named| named == permission))
        .map(str::to_owned)
        .collect()
}

/// A custom role as grants use it: the permissions the code still knows.
pub(crate) fn custom_role(id: Uuid, permissions: &[String]) -> Role {
    Role::Custom(Arc::new(CustomRole {
        id: RoleId(id),
        permissions: permissions
            .iter()
            .filter_map(|permission| user_permission(permission))
            .collect(),
    }))
}

impl Store {
    /// Every role: the predefined ones, then custom roles by name.
    pub async fn list_roles(&self) -> Result<Vec<RoleResponse>, StorageError> {
        let rows: Vec<RoleRow> =
            sqlx::query_as(&format!("SELECT {ROLE_COLUMNS} FROM roles ORDER BY name"))
                .fetch_all(&self.pool)
                .await?;
        Ok(predefined_roles()
            .chain(rows.into_iter().map(RoleResponse::from))
            .collect())
    }

    /// A custom role.
    pub async fn get_role(&self, role_id: RoleId) -> Result<RoleResponse, StorageError> {
        sqlx::query_as::<_, RoleRow>(&format!("SELECT {ROLE_COLUMNS} FROM roles WHERE id = $1"))
            .bind(role_id.0)
            .fetch_optional(&self.pool)
            .await?
            .map(RoleResponse::from)
            .ok_or(StorageError::RoleNotFound)
    }

    /// The role `reference` names, with what it allows.
    pub async fn resolve_role(&self, reference: RoleRef) -> Result<Role, StorageError> {
        match reference {
            RoleRef::Predefined(role) => Ok(Role::Predefined(role)),
            RoleRef::Custom(id) => {
                let permissions: Vec<String> =
                    sqlx::query_scalar("SELECT permissions FROM roles WHERE id = $1")
                        .bind(id.0)
                        .fetch_optional(&self.pool)
                        .await?
                        .ok_or(StorageError::RoleNotFound)?;
                Ok(custom_role(id.0, &permissions))
            }
        }
    }

    /// Defines a custom role.
    pub async fn create_role(
        &self,
        request: CreateRoleRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RoleResponse, StorageError> {
        validate_create_role(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(ROLE_CREATE_SCOPE, &request)?;
        self.run_command(
            ROLE_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row: RoleRow = sqlx::query_as(&format!(
                    "INSERT INTO roles (id, name, description, permissions, created_by)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING {ROLE_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(&request.name)
                .bind(&request.description)
                .bind(canonical(&request.permissions))
                .bind(actor.map(|user| user.0))
                .fetch_one(&mut **transaction)
                .await
                .map_err(|error| unique_as(error, || StorageError::NameTaken))?;
                let response = RoleResponse::from(row);
                let event = NewEvent::new(
                    "role",
                    response_id(&response),
                    "io.magentos.role.created.v1",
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

    /// Changes what of a custom role `request` names; new permissions apply
    /// to every binding of it at once.
    pub async fn update_role(
        &self,
        role_id: RoleId,
        request: UpdateRoleRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RoleResponse, StorageError> {
        validate_update_role(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(ROLE_UPDATE_SCOPE, &(role_id, &request))?;
        self.run_command(
            ROLE_UPDATE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row: RoleRow = sqlx::query_as(&format!(
                    "UPDATE roles SET
                         name = COALESCE($2, name),
                         description = COALESCE($3, description),
                         permissions = COALESCE($4, permissions),
                         updated_at = now()
                     WHERE id = $1
                     RETURNING {ROLE_COLUMNS}"
                ))
                .bind(role_id.0)
                .bind(request.name.as_deref())
                .bind(request.description.as_deref())
                .bind(request.permissions.as_deref().map(canonical))
                .fetch_optional(&mut **transaction)
                .await
                .map_err(|error| unique_as(error, || StorageError::NameTaken))?
                .ok_or(StorageError::RoleNotFound)?;
                let response = RoleResponse::from(row);
                let event = NewEvent::new(
                    "role",
                    role_id.0,
                    "io.magentos.role.updated.v1",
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

    /// Deletes a custom role no binding gives.
    pub async fn delete_role(
        &self,
        role_id: RoleId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RoleResponse, StorageError> {
        let hash = request_hash(ROLE_DELETE_SCOPE, &role_id)?;
        self.run_command(
            ROLE_DELETE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let bound: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM role_bindings WHERE custom_role_id = $1)",
                )
                .bind(role_id.0)
                .fetch_one(&mut **transaction)
                .await?;
                if bound {
                    return Err(StorageError::RoleInUse);
                }
                let row: RoleRow = sqlx::query_as(&format!(
                    "DELETE FROM roles WHERE id = $1 RETURNING {ROLE_COLUMNS}"
                ))
                .bind(role_id.0)
                .fetch_optional(&mut **transaction)
                .await
                // A binding given meanwhile holds a key on the role.
                .map_err(|error| match &error {
                    sqlx::Error::Database(database) if database.is_foreign_key_violation() => {
                        StorageError::RoleInUse
                    }
                    _ => error.into(),
                })?
                .ok_or(StorageError::RoleNotFound)?;
                let response = RoleResponse::from(row);
                let event = NewEvent::new(
                    "role",
                    role_id.0,
                    "io.magentos.role.deleted.v1",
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

    /// Where the scope a binding request names sits, or `None` when there is
    /// no such organization, project, or agent.
    pub async fn binding_scope_location(
        &self,
        request: &CreateRoleBindingRequest,
    ) -> Result<Option<Location>, StorageError> {
        validate_create_role_binding(request).map_err(StorageError::InvalidRequest)?;
        if let Some(agent) = request.agent_id {
            return self.agent_location(agent).await;
        }
        if let Some(project) = request.project_id {
            return self.project_location(project).await;
        }
        let Some(organization) = request.organization_id else {
            return Ok(None);
        };
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM organizations WHERE id = $1)")
                .bind(organization.0)
                .fetch_one(&self.pool)
                .await?;
        Ok(exists.then_some(Location {
            organization: Some(organization),
            project: None,
            agent: None,
        }))
    }

    /// Where the scope of `binding` sits, or `None` when there is no such
    /// binding.
    pub async fn role_binding_location(
        &self,
        binding: RoleBindingId,
    ) -> Result<Option<Location>, StorageError> {
        let row: Option<(Option<Uuid>, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT organization_id, project_id, agent_id FROM role_bindings WHERE id = $1",
        )
        .bind(binding.0)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            None => Ok(None),
            Some((_, _, Some(agent))) => self.agent_location(AgentId(agent)).await,
            Some((_, Some(project), None)) => self.project_location(ProjectId(project)).await,
            Some((organization, None, None)) => Ok(Some(Location {
                organization: organization.map(OrganizationId),
                project: None,
                agent: None,
            })),
        }
    }

    /// Gives a role. An agent's role can be given only on an agent someone
    /// registered; a subject holds a role on a scope once.
    pub async fn create_role_binding(
        &self,
        request: CreateRoleBindingRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RoleBindingResponse, StorageError> {
        validate_create_role_binding(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(ROLE_BINDING_CREATE_SCOPE, &request)?;
        self.run_command(
            ROLE_BINDING_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                check_binding_references(transaction, &request).await?;
                let (role, custom_role_id) = match request.role {
                    RoleRef::Predefined(role) => (Some(role.as_str()), None),
                    RoleRef::Custom(id) => (None, Some(id.0)),
                };
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO role_bindings (id, user_id, group_id, role, custom_role_id,
                         organization_id, project_id, agent_id, created_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                )
                .bind(id)
                .bind(request.user_id.map(|user| user.0))
                .bind(request.group_id.map(|group| group.0))
                .bind(role)
                .bind(custom_role_id)
                .bind(request.organization_id.map(|organization| organization.0))
                .bind(request.project_id.map(|project| project.0))
                .bind(request.agent_id.map(|agent| agent.0))
                .bind(actor.map(|user| user.0))
                .execute(&mut **transaction)
                .await
                .map_err(|error| unique_as(error, || StorageError::RoleBindingExists))?;
                let response = binding(transaction, RoleBindingId(id))
                    .await?
                    .ok_or(StorageError::RoleBindingNotFound)?;
                let event = NewEvent::new(
                    "role_binding",
                    id,
                    "io.magentos.role_binding.created.v1",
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

    /// Takes back a role.
    pub async fn delete_role_binding(
        &self,
        binding_id: RoleBindingId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RoleBindingResponse, StorageError> {
        let hash = request_hash(ROLE_BINDING_DELETE_SCOPE, &binding_id)?;
        self.run_command(
            ROLE_BINDING_DELETE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let response = binding(transaction, binding_id)
                    .await?
                    .ok_or(StorageError::RoleBindingNotFound)?;
                sqlx::query("DELETE FROM role_bindings WHERE id = $1")
                    .bind(binding_id.0)
                    .execute(&mut **transaction)
                    .await?;
                let event = NewEvent::new(
                    "role_binding",
                    binding_id.0,
                    "io.magentos.role_binding.deleted.v1",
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

    /// Role bindings oldest first, narrowed by `query`. Bindings on agents
    /// are listed where `agents` reaches: whoever holds a role on the agent,
    /// and whoever may see other people's agents there.
    pub async fn list_role_bindings(
        &self,
        query: &ListRoleBindingsQuery,
        agents: &AgentReach,
    ) -> Result<Vec<RoleBindingResponse>, StorageError> {
        let reach = AgentReachParameters::new(agents);
        let rows: Vec<BindingRow> = sqlx::query_as(&format!(
            "SELECT {BINDING_COLUMNS}
             FROM role_bindings binding
             LEFT JOIN roles custom ON custom.id = binding.custom_role_id
             LEFT JOIN agents agent ON agent.id = binding.agent_id
             LEFT JOIN projects project ON project.id = agent.project_id
             WHERE ($1::UUID IS NULL OR binding.user_id = $1)
               AND ($2::UUID IS NULL OR binding.group_id = $2)
               AND ($3::UUID IS NULL OR binding.organization_id = $3)
               AND ($4::UUID IS NULL OR binding.project_id = $4)
               AND ($5::UUID IS NULL OR binding.agent_id = $5)
               AND ($6::UUID IS NULL OR binding.custom_role_id = $6)
               AND (binding.agent_id IS NULL
                    OR binding.agent_id = ANY($8)
                    OR $9 OR project.organization_id = ANY($10) OR project.id = ANY($11))
             ORDER BY binding.created_at, binding.id
             LIMIT $7"
        ))
        .bind(query.user_id.map(|id| id.0))
        .bind(query.group_id.map(|id| id.0))
        .bind(query.organization_id.map(|id| id.0))
        .bind(query.project_id.map(|id| id.0))
        .bind(query.agent_id.map(|id| id.0))
        .bind(query.role_id.map(|id| id.0))
        .bind(i64::from(list_limit(query.limit)))
        .bind(reach.own)
        .bind(reach.others.0)
        .bind(reach.others.1)
        .bind(reach.others.2)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(RoleBindingResponse::try_from)
            .collect()
    }
}

async fn exists(
    transaction: &mut Transaction<'_, Postgres>,
    sql: &str,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(&mut **transaction)
        .await
}

fn response_id(response: &RoleResponse) -> Uuid {
    match response.role {
        RoleRef::Custom(id) => id.0,
        RoleRef::Predefined(_) => Uuid::nil(),
    }
}

async fn binding(
    transaction: &mut Transaction<'_, Postgres>,
    id: RoleBindingId,
) -> Result<Option<RoleBindingResponse>, StorageError> {
    let row: Option<BindingRow> = sqlx::query_as(&format!(
        "SELECT {BINDING_COLUMNS}
         FROM role_bindings binding
         LEFT JOIN roles custom ON custom.id = binding.custom_role_id
         WHERE binding.id = $1"
    ))
    .bind(id.0)
    .fetch_optional(&mut **transaction)
    .await?;
    row.map(RoleBindingResponse::try_from).transpose()
}

/// Refuses a binding whose subject, scope, or custom role does not exist, or
/// whose agent no one registered: such an agent's work is its project's, and
/// roles on the project reach it.
async fn check_binding_references(
    transaction: &mut Transaction<'_, Postgres>,
    request: &CreateRoleBindingRequest,
) -> Result<(), StorageError> {
    if let Some(user) = request.user_id
        && !exists(
            transaction,
            "SELECT EXISTS(SELECT 1 FROM users WHERE id = $1 FOR KEY SHARE)",
            user.0,
        )
        .await?
    {
        return Err(StorageError::UserNotFound);
    }
    if let Some(group) = request.group_id
        && !exists(
            transaction,
            "SELECT EXISTS(SELECT 1 FROM groups WHERE id = $1 FOR KEY SHARE)",
            group.0,
        )
        .await?
    {
        return Err(StorageError::GroupNotFound);
    }
    if let Some(organization) = request.organization_id
        && !exists(
            transaction,
            "SELECT EXISTS(SELECT 1 FROM organizations WHERE id = $1 FOR KEY SHARE)",
            organization.0,
        )
        .await?
    {
        return Err(StorageError::OrganizationNotFound);
    }
    if let Some(project) = request.project_id
        && !exists(
            transaction,
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id = $1 FOR KEY SHARE)",
            project.0,
        )
        .await?
    {
        return Err(StorageError::ProjectNotFound);
    }
    if let Some(agent) = request.agent_id {
        let owned: Option<bool> = sqlx::query_scalar(
            "SELECT owner_id IS NOT NULL FROM agents WHERE id = $1 FOR KEY SHARE",
        )
        .bind(agent.0)
        .fetch_optional(&mut **transaction)
        .await?;
        match owned {
            None => return Err(StorageError::AgentNotFound),
            Some(false) => return Err(StorageError::AgentNotOwned),
            Some(true) => {}
        }
    }
    if let RoleRef::Custom(role) = request.role
        && !exists(
            transaction,
            "SELECT EXISTS(SELECT 1 FROM roles WHERE id = $1 FOR KEY SHARE)",
            role.0,
        )
        .await?
    {
        return Err(StorageError::RoleNotFound);
    }
    Ok(())
}
