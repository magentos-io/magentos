//! Agents. Their keys belong to the identity service, which follows agents
//! from their events: disabling or deleting one here stops its keys there.
//!
//! The `agent_tokens` table only holds the keys issued before the identity
//! service took them over, until `magentos-identity import` has copied them.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentId, AgentResponse, CreateAgentRequest, ProjectId, UpdateAgentRequest, UserId,
    validate_create_agent, validate_update_agent,
};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    project_exists,
};

const AGENT_CREATE_SCOPE: &str = "agents.create";
const AGENT_UPDATE_SCOPE: &str = "agents.update";
const AGENT_DISABLE_SCOPE: &str = "agents.disable";
const AGENT_NAME_CONSTRAINT: &str = "agents_project_id_name_key";
const AGENT_COLUMNS: &str =
    "id, project_id, name, harness, model, duty, created_at, disabled_at, host_id, owner_id";

impl Store {
    /// Registers an agent in a project. Names are unique within a project.
    /// The person `actor` who registers it owns it; an agent the operator
    /// registers (`None`) belongs to no one.
    pub async fn create_agent(
        &self,
        project_id: ProjectId,
        request: CreateAgentRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AgentResponse, StorageError> {
        validate_create_agent(&request).map_err(StorageError::InvalidRequest)?;
        if !project_exists(&self.pool, project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        let hash = request_hash(AGENT_CREATE_SCOPE, &(project_id, &request, actor))?;
        self.run_command(
            AGENT_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, AgentRow>(&format!(
                    "INSERT INTO agents (id, project_id, name, harness, model, owner_id, duty)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)
                     RETURNING {AGENT_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(project_id.0)
                .bind(&request.name)
                .bind(&request.harness)
                .bind(&request.model)
                .bind(actor.map(|user| user.0))
                .bind(
                    request
                        .duty
                        .as_deref()
                        .unwrap_or(magentos_contracts::DUTY_DEVELOPER),
                )
                .fetch_one(&mut **transaction)
                .await
                .map_err(|error| match error {
                    sqlx::Error::Database(database)
                        if database.constraint() == Some(AGENT_NAME_CONSTRAINT) =>
                    {
                        StorageError::AgentNameTaken
                    }
                    other => StorageError::Database(other),
                })?;
                let response = AgentResponse::from(row);
                let event = NewEvent::new(
                    "agent",
                    response.id.0,
                    "io.magentos.agent.created.v1",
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

    /// Lists a project's agents, oldest first.
    pub async fn list_agents(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<AgentResponse>, StorageError> {
        if !project_exists(&self.pool, project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        let rows = sqlx::query_as::<_, AgentRow>(&format!(
            "SELECT {AGENT_COLUMNS} FROM agents WHERE project_id = $1 ORDER BY created_at, id"
        ))
        .bind(project_id.0)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(AgentResponse::from).collect())
    }

    /// Changes an agent's declared harness and model.
    ///
    /// An absent field is left alone and `null` clears it. Leases and changes
    /// keep the profile they snapshotted, so history is not rewritten.
    pub async fn update_agent(
        &self,
        agent_id: AgentId,
        request: UpdateAgentRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AgentResponse, StorageError> {
        validate_update_agent(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(AGENT_UPDATE_SCOPE, &(agent_id, &request))?;
        self.run_command(
            AGENT_UPDATE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                // `$2` says whether to touch the column, so that an explicit
                // `null` clears it and an absent field keeps it.
                let row = sqlx::query_as::<_, AgentRow>(&format!(
                    "UPDATE agents
                     SET harness = CASE WHEN $2 THEN $3 ELSE harness END,
                         model = CASE WHEN $4 THEN $5 ELSE model END,
                         duty = COALESCE($6, duty)
                     WHERE id = $1 RETURNING {AGENT_COLUMNS}"
                ))
                .bind(agent_id.0)
                .bind(request.harness.is_some())
                .bind(request.harness.clone().flatten())
                .bind(request.model.is_some())
                .bind(request.model.clone().flatten())
                .bind(request.duty.as_deref())
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::AgentNotFound)?;
                let response = AgentResponse::from(row);
                let event = NewEvent::new(
                    "agent",
                    response.id.0,
                    "io.magentos.agent.updated.v1",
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

    /// Disables an agent. Its `io.magentos.agent.disabled.v1` event stops its
    /// keys at the identity service; access tokens already exchanged last
    /// until they expire.
    ///
    /// Disabling twice keeps the first time. Leases the agent holds are left to
    /// expire; it can no longer renew them.
    pub async fn disable_agent(
        &self,
        agent_id: AgentId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AgentResponse, StorageError> {
        let hash = request_hash(AGENT_DISABLE_SCOPE, &agent_id)?;
        self.run_command(
            AGENT_DISABLE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, AgentRow>(&format!(
                    "UPDATE agents SET disabled_at = COALESCE(disabled_at, now())
                     WHERE id = $1 RETURNING {AGENT_COLUMNS}"
                ))
                .bind(agent_id.0)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::AgentNotFound)?;
                let response = AgentResponse::from(row);
                let event = NewEvent::new(
                    "agent",
                    response.id.0,
                    "io.magentos.agent.disabled.v1",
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
}

#[derive(FromRow)]
struct AgentRow {
    id: Uuid,
    project_id: Uuid,
    name: String,
    harness: Option<String>,
    model: Option<String>,
    duty: String,
    created_at: DateTime<Utc>,
    disabled_at: Option<DateTime<Utc>>,
    host_id: Option<Uuid>,
    owner_id: Option<Uuid>,
}

impl From<AgentRow> for AgentResponse {
    fn from(row: AgentRow) -> Self {
        Self {
            id: AgentId(row.id),
            mrn: magentos_contracts::Mrn::new("agent", row.id),
            project_id: ProjectId(row.project_id),
            name: row.name,
            harness: row.harness,
            model: row.model,
            duty: row.duty,
            created_at: row.created_at,
            disabled_at: row.disabled_at,
            host_id: row.host_id.map(magentos_contracts::RunnerHostId),
            owner_id: row.owner_id.map(UserId),
        }
    }
}
