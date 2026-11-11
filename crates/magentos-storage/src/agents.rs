//! Agents, their API tokens, and token authentication.
//!
//! A token is shown once, when it is issued. Magentos keeps its lookup prefix
//! and a SHA-256 of the whole token; the change log strips the hash, and the
//! idempotency record of the issuing request stores the metadata only.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AGENT_TOKEN_MARKER, AGENT_TOKEN_PREFIX_LENGTH, AGENT_TOKEN_SECRET_LENGTH, AgentId,
    AgentPrincipal, AgentResponse, AgentTokenId, AgentTokenResponse, CreateAgentRequest,
    IssueAgentTokenRequest, ProjectId, UpdateAgentRequest, UserId, agent_token_prefix,
    validate_create_agent, validate_update_agent,
};
use rand::{Rng, distributions::Alphanumeric};
use sqlx::FromRow;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    hash_value, project_exists,
};

const AGENT_CREATE_SCOPE: &str = "agents.create";
const AGENT_UPDATE_SCOPE: &str = "agents.update";
const AGENT_DISABLE_SCOPE: &str = "agents.disable";
const AGENT_TOKEN_ISSUE_SCOPE: &str = "agents.tokens.issue";
const AGENT_TOKEN_REVOKE_SCOPE: &str = "agents.tokens.revoke";
const AGENT_NAME_CONSTRAINT: &str = "agents_project_id_name_key";
const AGENT_COLUMNS: &str = "id, project_id, name, harness, model, created_at, disabled_at";
const TOKEN_COLUMNS: &str = "id, agent_id, prefix, created_at, expires_at, revoked_at";

impl Store {
    /// Registers an agent in a project. Names are unique within a project.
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
        let hash = request_hash(AGENT_CREATE_SCOPE, &(project_id, &request))?;
        self.run_command(
            AGENT_CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let row = sqlx::query_as::<_, AgentRow>(&format!(
                    "INSERT INTO agents (id, project_id, name, harness, model)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING {AGENT_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(project_id.0)
                .bind(&request.name)
                .bind(&request.harness)
                .bind(&request.model)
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
                         model = CASE WHEN $4 THEN $5 ELSE model END
                     WHERE id = $1 RETURNING {AGENT_COLUMNS}"
                ))
                .bind(agent_id.0)
                .bind(request.harness.is_some())
                .bind(request.harness.clone().flatten())
                .bind(request.model.is_some())
                .bind(request.model.clone().flatten())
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

    /// Disables an agent, which stops every one of its tokens from working.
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

    /// Issues a token to an enabled agent and returns it with its metadata.
    ///
    /// The plaintext token is returned only by the call that created it. A
    /// replay of the same request returns the metadata without `token`, because
    /// the stored response never contains the secret.
    pub async fn issue_agent_token(
        &self,
        agent_id: AgentId,
        request: IssueAgentTokenRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AgentTokenResponse, StorageError> {
        let token_id = Uuid::new_v4();
        let prefix = random_base62(AGENT_TOKEN_PREFIX_LENGTH);
        let token = format!(
            "{AGENT_TOKEN_MARKER}{prefix}_{}",
            random_base62(AGENT_TOKEN_SECRET_LENGTH)
        );
        let token_hash = hash_value(&token);

        let hash = request_hash(AGENT_TOKEN_ISSUE_SCOPE, &(agent_id, &request))?;
        let mut response = self
            .run_command(
                AGENT_TOKEN_ISSUE_SCOPE,
                idempotency_key,
                &hash,
                201,
                async |transaction| {
                    let disabled_at: Option<DateTime<Utc>> = sqlx::query_scalar(
                        "SELECT disabled_at FROM agents WHERE id = $1 FOR UPDATE",
                    )
                    .bind(agent_id.0)
                    .fetch_optional(&mut **transaction)
                    .await?
                    .ok_or(StorageError::AgentNotFound)?;
                    if disabled_at.is_some() {
                        return Err(StorageError::AgentDisabled);
                    }
                    let row = sqlx::query_as::<_, TokenRow>(&format!(
                        "INSERT INTO agent_tokens (id, agent_id, prefix, token_hash, expires_at)
                         VALUES ($1, $2, $3, $4,
                                 now() + make_interval(secs => $5::double precision))
                         RETURNING {TOKEN_COLUMNS}"
                    ))
                    .bind(token_id)
                    .bind(agent_id.0)
                    .bind(&prefix)
                    .bind(&token_hash)
                    .bind(request.expires_in_seconds.map(f64::from))
                    .fetch_one(&mut **transaction)
                    .await?;
                    let response = AgentTokenResponse::from(row);
                    let event = NewEvent::new(
                        "agent",
                        agent_id.0,
                        "io.magentos.agent.token_issued.v1",
                        &Audited::new(actor, &response),
                    )?;
                    Ok(Executed {
                        response,
                        events: vec![event],
                    })
                },
            )
            .await?;
        // Only the call that inserted this token may reveal it.
        if response.id.0 == token_id {
            response.token = Some(token);
        }
        Ok(response)
    }

    /// Lists an agent's tokens, oldest first, without their secrets.
    pub async fn list_agent_tokens(
        &self,
        agent_id: AgentId,
    ) -> Result<Vec<AgentTokenResponse>, StorageError> {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agents WHERE id = $1)")
            .bind(agent_id.0)
            .fetch_one(&self.pool)
            .await?;
        if !exists {
            return Err(StorageError::AgentNotFound);
        }
        let rows = sqlx::query_as::<_, TokenRow>(&format!(
            "SELECT {TOKEN_COLUMNS} FROM agent_tokens WHERE agent_id = $1
             ORDER BY created_at, id"
        ))
        .bind(agent_id.0)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(AgentTokenResponse::from).collect())
    }

    /// Revokes a token. Revoking twice keeps the first time.
    pub async fn revoke_agent_token(
        &self,
        token_id: AgentTokenId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AgentTokenResponse, StorageError> {
        let hash = request_hash(AGENT_TOKEN_REVOKE_SCOPE, &token_id)?;
        self.run_command(
            AGENT_TOKEN_REVOKE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, TokenRow>(&format!(
                    "UPDATE agent_tokens SET revoked_at = COALESCE(revoked_at, now())
                     WHERE id = $1 RETURNING {TOKEN_COLUMNS}"
                ))
                .bind(token_id.0)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::AgentTokenNotFound)?;
                let response = AgentTokenResponse::from(row);
                let event = NewEvent::new(
                    "agent",
                    response.agent_id.0,
                    "io.magentos.agent.token_revoked.v1",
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

    /// Returns the agent a bearer token authenticates, or `None`.
    ///
    /// One read and no transaction, so it is cheap enough for every request and
    /// never cached: a revoked or expired token (database time) or a disabled
    /// agent is refused on the very next request. The secret is compared by
    /// hash in constant time.
    pub async fn authenticate_agent(
        &self,
        token: &str,
    ) -> Result<Option<AgentPrincipal>, StorageError> {
        let Some(prefix) = agent_token_prefix(token) else {
            return Ok(None);
        };
        let row = sqlx::query_as::<_, (String, Uuid, Uuid)>(
            "SELECT token.token_hash, agent.id, agent.project_id
             FROM agent_tokens token
             JOIN agents agent ON agent.id = token.agent_id
             WHERE token.prefix = $1
               AND token.revoked_at IS NULL
               AND (token.expires_at IS NULL OR token.expires_at > now())
               AND agent.disabled_at IS NULL",
        )
        .bind(prefix)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.and_then(|(stored_hash, agent_id, project_id)| {
            bool::from(hash_value(token).as_bytes().ct_eq(stored_hash.as_bytes())).then_some(
                AgentPrincipal {
                    agent_id: AgentId(agent_id),
                    project_id: ProjectId(project_id),
                },
            )
        }))
    }
}

fn random_base62(length: usize) -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(length)
        .map(char::from)
        .collect()
}

#[derive(FromRow)]
struct AgentRow {
    id: Uuid,
    project_id: Uuid,
    name: String,
    harness: Option<String>,
    model: Option<String>,
    created_at: DateTime<Utc>,
    disabled_at: Option<DateTime<Utc>>,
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
            created_at: row.created_at,
            disabled_at: row.disabled_at,
        }
    }
}

#[derive(FromRow)]
struct TokenRow {
    id: Uuid,
    agent_id: Uuid,
    prefix: String,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}

impl From<TokenRow> for AgentTokenResponse {
    fn from(row: TokenRow) -> Self {
        Self {
            id: AgentTokenId(row.id),
            mrn: magentos_contracts::Mrn::new("agent_token", row.id),
            agent_id: AgentId(row.agent_id),
            prefix: row.prefix,
            created_at: row.created_at,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
            token: None,
        }
    }
}
