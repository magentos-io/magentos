//! The facts authorization decides from: the roles a person holds, and where a
//! resource sits. The decision itself is `magentos_domain::authorization`.

use magentos_contracts::{
    AgentId, ChangeId, OrganizationId, PredefinedRole, ProjectId, RepositoryId, RoleBindingId,
    TaskId, UserId,
};
use std::collections::HashMap;

use magentos_domain::authorization::{
    AgentReach, Grant, GrantScope, GrantSource, Location, Reach, Role,
};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{StorageError, Store, roles::custom_role};

#[derive(FromRow)]
struct BindingRow {
    id: Uuid,
    role: Option<String>,
    custom_role_id: Option<Uuid>,
    custom_permissions: Option<Vec<String>>,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    agent_id: Option<Uuid>,
}

#[derive(FromRow)]
struct LocationRow {
    organization_id: Option<Uuid>,
    project_id: Uuid,
    /// The agent someone owns that the resource is or belongs to.
    private_agent_id: Option<Uuid>,
}

impl From<LocationRow> for Location {
    fn from(row: LocationRow) -> Self {
        Self {
            organization: row.organization_id.map(OrganizationId),
            project: Some(ProjectId(row.project_id)),
            agent: row.private_agent_id.map(AgentId),
        }
    }
}

/// An [`AgentReach`] as query parameters: those of [`reach_parameters`] for
/// agents no one owns and for other people's agents, then the caller's own
/// agents, for
/// `CASE WHEN agent.owner_id IS NULL THEN <shared> ELSE agent.id = ANY($n+6)
/// OR <others> END`.
pub(crate) struct AgentReachParameters {
    pub(crate) shared: (bool, Vec<Uuid>, Vec<Uuid>),
    pub(crate) others: (bool, Vec<Uuid>, Vec<Uuid>),
    pub(crate) own: Vec<Uuid>,
}

impl AgentReachParameters {
    pub(crate) fn new(reach: &AgentReach) -> Self {
        Self {
            shared: reach_parameters(&reach.shared),
            others: reach_parameters(&reach.others),
            own: reach.own.iter().map(|agent| agent.0).collect(),
        }
    }
}

/// The SQL condition of [`AgentReachParameters`] bound from `$first`, over
/// the aliases `agent` and `project`.
pub(crate) fn agent_reach_condition(first: usize) -> String {
    let n = |offset: usize| first + offset;
    format!(
        "CASE WHEN agent.owner_id IS NULL
             THEN (${} OR project.organization_id = ANY(${}) OR project.id = ANY(${}))
             ELSE (agent.id = ANY(${}) OR ${} OR project.organization_id = ANY(${})
                   OR project.id = ANY(${}))
         END",
        n(0),
        n(1),
        n(2),
        n(6),
        n(3),
        n(4),
        n(5),
    )
}

/// `reach` as query parameters: whether it is everywhere, then its
/// organizations and projects, for
/// `($n OR project.organization_id = ANY($n+1) OR project.id = ANY($n+2))`.
fn reach_parameters(reach: &Reach) -> (bool, Vec<Uuid>, Vec<Uuid>) {
    match reach {
        Reach::Everywhere => (true, Vec::new(), Vec::new()),
        Reach::Within {
            organizations,
            projects,
        } => (
            false,
            organizations.iter().map(|id| id.0).collect(),
            projects.iter().map(|id| id.0).collect(),
        ),
    }
}

impl Store {
    /// The roles `user` holds on organizations, projects, and agents: their
    /// role bindings, predefined or custom, those of the groups they are in
    /// and of these groups' parents, and `owner` on each project and agent
    /// they own.
    pub async fn held_grants(&self, user: UserId) -> Result<Vec<Grant>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let bindings: Vec<BindingRow> = sqlx::query_as(
            "WITH RECURSIVE memberships(group_id) AS (
                 SELECT group_id FROM group_members WHERE user_id = $1
                 UNION
                 SELECT parent.parent_group_id FROM groups parent
                 JOIN memberships member ON member.group_id = parent.id
                 WHERE parent.parent_group_id IS NOT NULL
             )
             SELECT binding.id, binding.role, binding.custom_role_id,
                    custom.permissions AS custom_permissions,
                    binding.organization_id, binding.project_id, binding.agent_id
             FROM role_bindings binding
             LEFT JOIN roles custom ON custom.id = binding.custom_role_id
             WHERE binding.user_id = $1
                OR binding.group_id IN (SELECT group_id FROM memberships)",
        )
        .bind(user.0)
        .fetch_all(&mut *transaction)
        .await?;
        let owned: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE user_id = $1")
            .bind(user.0)
            .fetch_all(&mut *transaction)
            .await?;
        let agents: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM agents WHERE owner_id = $1")
            .bind(user.0)
            .fetch_all(&mut *transaction)
            .await?;

        let mut grants = Vec::with_capacity(bindings.len() + owned.len() + agents.len());
        // Every grant of a custom role shares one copy of it.
        let mut custom: HashMap<Uuid, Role> = HashMap::new();
        for row in bindings {
            let role = match (row.role, row.custom_role_id, row.custom_permissions) {
                (Some(name), None, _) => Role::Predefined(
                    PredefinedRole::parse(&name).ok_or(StorageError::InvalidRoleBinding)?,
                ),
                (None, Some(id), Some(permissions)) => custom
                    .entry(id)
                    .or_insert_with(|| custom_role(id, &permissions))
                    .clone(),
                _ => return Err(StorageError::InvalidRoleBinding),
            };
            let scope = match (row.organization_id, row.project_id, row.agent_id) {
                (Some(organization), None, None) => {
                    GrantScope::Organization(OrganizationId(organization))
                }
                (None, Some(project), None) => GrantScope::Project(ProjectId(project)),
                (None, None, Some(agent)) => GrantScope::Agent(AgentId(agent)),
                _ => return Err(StorageError::InvalidRoleBinding),
            };
            grants.push(Grant {
                role,
                scope,
                source: GrantSource::Binding(RoleBindingId(row.id)),
            });
        }
        grants.extend(owned.into_iter().map(|project| Grant {
            role: Role::Predefined(PredefinedRole::Owner),
            scope: GrantScope::Project(ProjectId(project)),
            source: GrantSource::ProjectOwner,
        }));
        grants.extend(agents.into_iter().map(|agent| Grant {
            role: Role::Predefined(PredefinedRole::Owner),
            scope: GrantScope::Agent(AgentId(agent)),
            source: GrantSource::AgentOwner,
        }));
        Ok(grants)
    }

    /// Where `project` sits, or `None` when there is no such project.
    pub async fn project_location(
        &self,
        project: ProjectId,
    ) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let row: Option<LocationRow> = sqlx::query_as(
            "SELECT organization_id, id AS project_id, NULL::UUID AS private_agent_id
             FROM projects WHERE id = $1",
        )
        .bind(project.0)
        .fetch_optional(&mut *transaction)
        .await?;
        Ok(row.map(Location::from))
    }

    /// Where the work on `task` sits: its project, and the agent of the
    /// attempt `epoch`, or of the latest attempt, when someone owns that
    /// agent. `None` when there is no such task.
    pub async fn attempt_location(
        &self,
        task: TaskId,
        epoch: Option<i64>,
    ) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let row: Option<LocationRow> = sqlx::query_as(
            "SELECT project.organization_id, project.id AS project_id,
                    agent.id AS private_agent_id
             FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             JOIN projects project ON project.id = repository.project_id
             LEFT JOIN LATERAL (
                 SELECT attempt.agent_id FROM (
                     SELECT lease.holder_id AS agent_id, lease.epoch, 0 AS source
                     FROM leases lease
                     WHERE lease.resource_type = 'task' AND lease.resource_id = task.id
                     UNION ALL
                     SELECT activity.agent_id, activity.lease_epoch, 1
                     FROM attempt_activity activity WHERE activity.task_id = task.id
                 ) attempt
                 WHERE $2::BIGINT IS NULL OR attempt.epoch = $2
                 ORDER BY attempt.epoch DESC, attempt.source
                 LIMIT 1
             ) attempt ON TRUE
             LEFT JOIN agents agent
                 ON agent.id = attempt.agent_id AND agent.owner_id IS NOT NULL
             WHERE task.id = $1",
        )
        .bind(task.0)
        .bind(epoch)
        .fetch_optional(&mut *transaction)
        .await?;
        Ok(row.map(Location::from))
    }

    /// Where `task` sits, or `None` when there is no such task.
    pub async fn task_location(&self, task: TaskId) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let row: Option<LocationRow> = sqlx::query_as(
            "SELECT project.organization_id, project.id AS project_id,
                    NULL::UUID AS private_agent_id
             FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             JOIN projects project ON project.id = repository.project_id
             WHERE task.id = $1",
        )
        .bind(task.0)
        .fetch_optional(&mut *transaction)
        .await?;
        Ok(row.map(Location::from))
    }

    /// Where `organization` sits: it has no project, so only a role held on
    /// the organization or the whole deployment covers it. `None` when there
    /// is no such organization.
    pub async fn organization_location(
        &self,
        organization: OrganizationId,
    ) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let found: Option<Uuid> = sqlx::query_scalar("SELECT id FROM organizations WHERE id = $1")
            .bind(organization.0)
            .fetch_optional(&mut *transaction)
            .await?;
        Ok(found.map(|id| Location {
            organization: Some(OrganizationId(id)),
            project: None,
            agent: None,
        }))
    }

    /// Where `repository` sits, or `None` when there is no such repository.
    pub async fn repository_location(
        &self,
        repository: RepositoryId,
    ) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let row: Option<LocationRow> = sqlx::query_as(
            "SELECT project.organization_id, project.id AS project_id,
                    NULL::UUID AS private_agent_id
             FROM repositories repository
             JOIN projects project ON project.id = repository.project_id
             WHERE repository.id = $1",
        )
        .bind(repository.0)
        .fetch_optional(&mut *transaction)
        .await?;
        Ok(row.map(Location::from))
    }

    /// Where `change` sits (that of its task), or `None` when there is no
    /// such change.
    pub async fn change_location(
        &self,
        change: ChangeId,
    ) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let row: Option<LocationRow> = sqlx::query_as(
            "SELECT project.organization_id, project.id AS project_id,
                    NULL::UUID AS private_agent_id
             FROM changes change
             JOIN tasks task ON task.id = change.task_id
             JOIN repositories repository ON repository.id = task.repository_id
             JOIN projects project ON project.id = repository.project_id
             WHERE change.id = $1",
        )
        .bind(change.0)
        .fetch_optional(&mut *transaction)
        .await?;
        Ok(row.map(Location::from))
    }

    /// Where `agent` sits, with the agent itself when someone owns it, or
    /// `None` when there is no such agent.
    pub async fn agent_location(&self, agent: AgentId) -> Result<Option<Location>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let row: Option<LocationRow> = sqlx::query_as(
            "SELECT project.organization_id, project.id AS project_id,
                    CASE WHEN agent.owner_id IS NOT NULL THEN agent.id END AS private_agent_id
             FROM agents agent
             JOIN projects project ON project.id = agent.project_id
             WHERE agent.id = $1",
        )
        .bind(agent.0)
        .fetch_optional(&mut *transaction)
        .await?;
        Ok(row.map(Location::from))
    }
}
