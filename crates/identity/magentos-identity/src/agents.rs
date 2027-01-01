//! Agents and their keys.
//!
//! The control plane owns agents; the identity service keeps the little it
//! needs to trust a key, each agent's project and whether it may still act,
//! from the control plane's events. The keys themselves live only here.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AGENT_TOKEN_MARKER, AGENT_TOKEN_PREFIX_LENGTH, AGENT_TOKEN_SECRET_LENGTH, AgentId,
    AgentPrincipal, AgentTokenId, AgentTokenResponse, IssueAgentTokenRequest, Mrn, ProjectId,
    agent_token_prefix,
};
use rand::{Rng, distributions::Alphanumeric};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use subtle::ConstantTimeEq;
use thiserror::Error;
use uuid::Uuid;

use crate::db::{self, CommandError};

const ISSUE_SCOPE: &str = "agent_keys.issue";
const REVOKE_SCOPE: &str = "agent_keys.revoke";
const KEY_COLUMNS: &str = "id, agent_id, prefix, created_at, expires_at, revoked_at";

/// Why an agent key operation was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AgentKeyError {
    /// The control plane never announced this agent, or deleted it.
    #[error(
        "the identity service does not know this agent: it learns of new agents from the \
         control plane's events, within seconds when the event bus runs"
    )]
    AgentNotFound,
    /// The agent is disabled: it gets no new key.
    #[error("the agent is disabled")]
    AgentDisabled,
    /// No such key.
    #[error("agent key not found")]
    KeyNotFound,
}

/// What an agent is, as far as its keys are concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownAgent {
    /// The agent.
    pub agent_id: AgentId,
    /// Its project.
    pub project_id: ProjectId,
    /// When it was disabled.
    pub disabled_at: Option<DateTime<Utc>>,
    /// The person who registered it; `None` when the operator did.
    pub owner_id: Option<magentos_contracts::UserId>,
    /// Its name, when the event carried one.
    pub name: Option<String>,
}

/// Records what an agent event says about an agent. Events may arrive more
/// than once but in order, so the latest one wins.
pub async fn record_agent(
    transaction: &mut Transaction<'static, Postgres>,
    agent: KnownAgent,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO known_agents (agent_id, project_id, disabled_at, owner_id, name)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (agent_id) DO UPDATE
            SET project_id = EXCLUDED.project_id,
                disabled_at = EXCLUDED.disabled_at,
                owner_id = EXCLUDED.owner_id,
                name = COALESCE(EXCLUDED.name, known_agents.name),
                updated_at = now()",
    )
    .bind(agent.agent_id.0)
    .bind(agent.project_id.0)
    .bind(agent.disabled_at)
    .bind(agent.owner_id.map(|owner| owner.0))
    .bind(agent.name)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Marks an agent deleted, or every agent of a deleted project.
pub async fn record_deletion(
    transaction: &mut Transaction<'static, Postgres>,
    column: DeletedBy,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    let column = match column {
        DeletedBy::Agent => "agent_id",
        DeletedBy::Project => "project_id",
    };
    sqlx::query(&format!(
        "UPDATE known_agents SET deleted_at = COALESCE(deleted_at, now()), updated_at = now()
         WHERE {column} = $1"
    ))
    .bind(id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// What a deletion event removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletedBy {
    /// One agent.
    Agent,
    /// A project, with all its agents.
    Project,
}

/// Issues a key, returned with its secret by the call that created it only.
/// A replay of the same request returns the metadata without the secret.
pub async fn issue_key(
    pool: &PgPool,
    agent_id: AgentId,
    request: &IssueAgentTokenRequest,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<AgentTokenResponse, CommandError<AgentKeyError>> {
    let key_id = Uuid::new_v4();
    let prefix = random_base62(AGENT_TOKEN_PREFIX_LENGTH);
    let key = format!(
        "{AGENT_TOKEN_MARKER}{prefix}_{}",
        random_base62(AGENT_TOKEN_SECRET_LENGTH)
    );
    let key_hash = hash_key(&key);
    let request_hash = hash_key(&format!("{}:{:?}", agent_id.0, request.expires_in_seconds));

    let mut response = db::run_command(
        pool,
        ISSUE_SCOPE,
        actor,
        idempotency_key,
        &request_hash,
        201,
        async |transaction| {
            let agent = sqlx::query_as::<_, (Option<DateTime<Utc>>,)>(
                "SELECT disabled_at FROM known_agents
                 WHERE agent_id = $1 AND deleted_at IS NULL FOR UPDATE",
            )
            .bind(agent_id.0)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(CommandError::Refused(AgentKeyError::AgentNotFound))?;
            if agent.0.is_some() {
                return Err(CommandError::Refused(AgentKeyError::AgentDisabled));
            }
            let row = sqlx::query_as::<_, KeyRow>(&format!(
                "INSERT INTO agent_keys (id, agent_id, prefix, key_hash, expires_at)
                 VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5::double precision))
                 RETURNING {KEY_COLUMNS}"
            ))
            .bind(key_id)
            .bind(agent_id.0)
            .bind(&prefix)
            .bind(&key_hash)
            .bind(request.expires_in_seconds.map(f64::from))
            .fetch_one(&mut **transaction)
            .await?;
            Ok(AgentTokenResponse::from(row))
        },
    )
    .await?;
    // Only the call that inserted this key may reveal it.
    if response.id.0 == key_id {
        response.token = Some(key);
    }
    Ok(response)
}

/// Lists an agent's keys, oldest first, without their secrets.
pub async fn list_keys(
    pool: &PgPool,
    agent_id: AgentId,
) -> Result<Vec<AgentTokenResponse>, CommandError<AgentKeyError>> {
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM known_agents WHERE agent_id = $1 AND deleted_at IS NULL)",
    )
    .bind(agent_id.0)
    .fetch_one(pool)
    .await?;
    if !known {
        return Err(CommandError::Refused(AgentKeyError::AgentNotFound));
    }
    let rows = sqlx::query_as::<_, KeyRow>(&format!(
        "SELECT {KEY_COLUMNS} FROM agent_keys WHERE agent_id = $1 ORDER BY created_at, id"
    ))
    .bind(agent_id.0)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(AgentTokenResponse::from).collect())
}

/// Revokes a key. Revoking twice keeps the first time.
pub async fn revoke_key(
    pool: &PgPool,
    key_id: AgentTokenId,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<AgentTokenResponse, CommandError<AgentKeyError>> {
    db::run_command(
        pool,
        REVOKE_SCOPE,
        actor,
        idempotency_key,
        &key_id.0.to_string(),
        200,
        async |transaction| {
            let row = sqlx::query_as::<_, KeyRow>(&format!(
                "UPDATE agent_keys SET revoked_at = COALESCE(revoked_at, now())
                 WHERE id = $1 RETURNING {KEY_COLUMNS}"
            ))
            .bind(key_id.0)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(CommandError::Refused(AgentKeyError::KeyNotFound))?;
            Ok(AgentTokenResponse::from(row))
        },
    )
    .await
}

/// The agent a key belongs to, if the key is live and the agent may act:
/// not revoked, not expired (database time), and its agent neither disabled
/// nor deleted. Also the key's id, which access tokens carry as `sid`.
pub async fn authenticate(
    pool: &PgPool,
    key: &str,
) -> Result<Option<(AgentPrincipal, Uuid)>, sqlx::Error> {
    let Some(prefix) = agent_token_prefix(key) else {
        return Ok(None);
    };
    let row = sqlx::query_as::<_, (String, Uuid, Uuid, Uuid)>(
        "SELECT key.key_hash, key.id, agent.agent_id, agent.project_id
         FROM agent_keys key
         JOIN known_agents agent ON agent.agent_id = key.agent_id
         WHERE key.prefix = $1
           AND key.revoked_at IS NULL
           AND (key.expires_at IS NULL OR key.expires_at > now())
           AND agent.disabled_at IS NULL
           AND agent.deleted_at IS NULL",
    )
    .bind(prefix)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(stored, key_id, agent_id, project_id)| {
        bool::from(hash_key(key).as_bytes().ct_eq(stored.as_bytes())).then_some((
            AgentPrincipal {
                agent_id: AgentId(agent_id),
                project_id: ProjectId(project_id),
            },
            key_id,
        ))
    }))
}

/// SHA-256 of a key, in lower-case hex: what the control plane stored too.
pub(crate) fn hash_key(key: &str) -> String {
    format!("{:x}", Sha256::digest(key.as_bytes()))
}

pub(crate) fn random_base62(length: usize) -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(length)
        .map(char::from)
        .collect()
}

#[derive(FromRow)]
struct KeyRow {
    id: Uuid,
    agent_id: Uuid,
    prefix: String,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}

impl From<KeyRow> for AgentTokenResponse {
    fn from(row: KeyRow) -> Self {
        Self {
            id: AgentTokenId(row.id),
            mrn: Mrn::new("agent_token", row.id),
            agent_id: AgentId(row.agent_id),
            prefix: row.prefix,
            created_at: row.created_at,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
            token: None,
        }
    }
}
