//! The sessions of connected clients, as their person sees and ends them.
//!
//! A connected client (see [`crate::oauth`]) holds a session that acts as one
//! of the person's agents. The person lists theirs and ends any of them; the
//! client's next refresh then fails, and its access token, at most one
//! lifetime old, is the last thing it holds.

use magentos_contracts::{AgentId, ConnectedSessionId, ConnectedSessionResponse};
use sqlx::{FromRow, PgPool};
use thiserror::Error;
use uuid::Uuid;

use crate::db::{self, CommandError};

const REVOKE_SCOPE: &str = "oauth.sessions.revoke";
/// Most sessions listed.
const MAX_LISTED: i64 = 200;
const COLUMNS: &str = "s.id, s.oauth_client_id AS client_id, c.client_name, s.agent_id,
    k.name AS agent_name, s.created_at, s.refreshed_at AS last_used_at, s.expires_at, s.revoked_at";

/// Why ending a session was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConnectedSessionError {
    /// No such session of this person.
    #[error("connected session not found")]
    NotFound,
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    client_id: String,
    client_name: String,
    agent_id: Uuid,
    agent_name: Option<String>,
    created_at: chrono::DateTime<chrono::Utc>,
    last_used_at: chrono::DateTime<chrono::Utc>,
    expires_at: chrono::DateTime<chrono::Utc>,
    revoked_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl From<Row> for ConnectedSessionResponse {
    fn from(row: Row) -> Self {
        Self {
            id: ConnectedSessionId(row.id),
            client_id: row.client_id,
            client_name: row.client_name,
            agent_id: AgentId(row.agent_id),
            agent_name: row.agent_name,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
        }
    }
}

/// The live sessions of connected clients that `user_id` approved, most
/// recently used first.
pub async fn list(
    pool: &PgPool,
    user_id: Uuid,
) -> Result<Vec<ConnectedSessionResponse>, sqlx::Error> {
    let rows = sqlx::query_as::<_, Row>(&format!(
        "SELECT {COLUMNS}
         FROM sessions s
              JOIN oauth_clients c ON c.client_id = s.oauth_client_id
              LEFT JOIN known_agents k ON k.agent_id = s.agent_id
         WHERE s.user_id = $1 AND s.agent_id IS NOT NULL AND s.revoked_at IS NULL
           AND s.expires_at > now() AND s.idle_expires_at > now()
         ORDER BY s.refreshed_at DESC, s.id LIMIT $2"
    ))
    .bind(user_id)
    .bind(MAX_LISTED)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Ends the session `session_id` of `user_id`. Ending it twice changes
/// nothing; another person's session is not found.
pub async fn revoke(
    pool: &PgPool,
    user_id: Uuid,
    session_id: ConnectedSessionId,
    actor: Option<&str>,
    idempotency_key: &str,
) -> Result<ConnectedSessionResponse, CommandError<ConnectedSessionError>> {
    db::run_command(
        pool,
        REVOKE_SCOPE,
        actor,
        idempotency_key,
        &format!("{user_id}:{}", session_id.0),
        200,
        async |transaction| {
            let updated = sqlx::query_scalar::<_, Uuid>(
                "UPDATE sessions
                 SET revoked_at = COALESCE(revoked_at, now()),
                     revoked_reason = COALESCE(revoked_reason, 'revoked')
                 WHERE id = $1 AND user_id = $2 AND agent_id IS NOT NULL
                 RETURNING id",
            )
            .bind(session_id.0)
            .bind(user_id)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(CommandError::Refused(ConnectedSessionError::NotFound))?;
            let row = sqlx::query_as::<_, Row>(&format!(
                "SELECT {COLUMNS}
                 FROM sessions s
                      JOIN oauth_clients c ON c.client_id = s.oauth_client_id
                      LEFT JOIN known_agents k ON k.agent_id = s.agent_id
                 WHERE s.id = $1"
            ))
            .bind(updated)
            .fetch_one(&mut **transaction)
            .await?;
            Ok(row.into())
        },
    )
    .await
}
