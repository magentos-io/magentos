//! `magentos-identity import --from <control plane DATABASE_URL>`: copies the
//! control plane's agents, agent tokens, and users into the identity
//! database, once, when agent keys and accounts move here.
//!
//! The control plane only stored each token's prefix and SHA-256, and those
//! are copied unchanged, so every key already handed to an agent keeps
//! working. Each user becomes an invited account without an email, which an
//! operator completes before its holder can sign in. The import only reads the control plane's database, and running
//! it again changes nothing that is already there. It is the one time the
//! identity service reads that database; afterwards events keep it current.

use chrono::{DateTime, Utc};
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

use crate::{
    accounts,
    agents::{self, KnownAgent},
    db,
};

const IMPORT_OPERATION: &str = "import.control_plane";

/// What an import copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    /// Agents recorded or refreshed.
    pub agents: u64,
    /// Keys copied; keys already present are left as they are.
    pub keys: u64,
    /// Users adopted as accounts; accounts already present are left alone.
    pub users: u64,
}

type UserRow = (Uuid, String, DateTime<Utc>);

/// An agent: id, project, when disabled, owner, and name.
type AgentRow = (Uuid, Uuid, Option<DateTime<Utc>>, Option<Uuid>, String);

type TokenRow = (
    Uuid,
    Uuid,
    String,
    String,
    DateTime<Utc>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
);

/// Copies agents and their tokens from the control plane at `source_url`.
pub async fn import_control_plane(
    identity: &PgPool,
    source_url: &str,
) -> Result<Imported, sqlx::Error> {
    let source = PgPoolOptions::new()
        .max_connections(1)
        .connect(source_url)
        .await?;
    let agents = sqlx::query_as::<_, AgentRow>(
        "SELECT id, project_id, disabled_at, owner_id, name FROM agents ORDER BY created_at, id",
    )
    .fetch_all(&source)
    .await?;
    let tokens = sqlx::query_as::<_, TokenRow>(
        "SELECT id, agent_id, prefix, token_hash, created_at, expires_at, revoked_at
         FROM agent_tokens ORDER BY created_at, id",
    )
    .fetch_all(&source)
    .await?;
    let users = sqlx::query_as::<_, UserRow>(
        "SELECT id, name, created_at FROM users ORDER BY created_at, id",
    )
    .fetch_all(&source)
    .await?;
    source.close().await;
    copy(identity, &agents, &tokens, &users).await
}

async fn copy(
    identity: &PgPool,
    agents: &[AgentRow],
    tokens: &[TokenRow],
    users: &[UserRow],
) -> Result<Imported, sqlx::Error> {
    let mut transaction = db::begin_change(identity, IMPORT_OPERATION, None).await?;
    let mut imported = Imported::default();
    for (agent_id, project_id, disabled_at, owner_id, name) in agents {
        agents::record_agent(
            &mut transaction,
            KnownAgent {
                agent_id: magentos_contracts::AgentId(*agent_id),
                project_id: magentos_contracts::ProjectId(*project_id),
                disabled_at: *disabled_at,
                owner_id: owner_id.map(magentos_contracts::UserId),
                name: Some(name.clone()),
            },
        )
        .await?;
        imported.agents += 1;
    }
    for (id, agent_id, prefix, hash, created_at, expires_at, revoked_at) in tokens {
        imported.keys += sqlx::query(
            "INSERT INTO agent_keys (id, agent_id, prefix, key_hash, created_at, expires_at, revoked_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(id)
        .bind(agent_id)
        .bind(prefix)
        .bind(hash)
        .bind(created_at)
        .bind(expires_at)
        .bind(revoked_at)
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    }
    for (user_id, name, created_at) in users {
        if accounts::adopt_user(&mut transaction, *user_id, name, *created_at).await? {
            imported.users += 1;
        }
    }
    transaction.commit().await?;
    Ok(imported)
}
