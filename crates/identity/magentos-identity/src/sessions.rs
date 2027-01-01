//! Sessions: a signed-in person's refresh token, `mis_<prefix>_<secret>`.
//!
//! Only the prefix and a SHA-256 of the token are stored. Each refresh
//! replaces the secret and keeps the hash of the one it replaced: a token
//! presented again after it was replaced was copied, so the session ends,
//! unless the replacement was only [`REUSE_GRACE`] ago: two tabs refreshing
//! at once, or a lost answer retried, are not a theft.
//! A session also ends when unused for its idle timeout, at its maximum
//! lifetime, on logout, or when its account is disabled.

use chrono::{DateTime, Utc};
use magentos_auth_token::{ACCESS_TOKEN_AUDIENCE, AccessClaims, Actor, MCP_SCOPE, TokenKind};
use magentos_contracts::{
    AGENT_TOKEN_PREFIX_LENGTH, AGENT_TOKEN_SECRET_LENGTH, InstanceRole, ProjectId,
    SESSION_TOKEN_MARKER,
};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::{
    agents::{hash_key, random_base62},
    db,
};

const REFRESH_OPERATION: &str = "sessions.refresh";
const LOGOUT_OPERATION: &str = "sessions.logout";

/// How long after a refresh the replaced session token is still accepted
/// once, without ending the session.
pub const REUSE_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// How long sessions last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionPolicy {
    /// A session unused this long ends.
    pub idle_timeout: chrono::Duration,
    /// A session ends this long after sign-in, used or not.
    pub max_lifetime: chrono::Duration,
}

/// The agent a connected client acts as, for the person of the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delegation {
    /// The agent whose tokens the session gets.
    pub agent_id: Uuid,
    /// Its project.
    pub project_id: Uuid,
}

/// Who a session signs in, as an access token says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionHolder {
    /// The session.
    pub session_id: Uuid,
    /// Its user.
    pub user_id: Uuid,
    /// The provider they signed in through.
    pub provider_id: Uuid,
    /// What they may do across the deployment.
    pub instance_role: InstanceRole,
    /// The agent a connected client acts as: the session's tokens are the
    /// agent's, and name the person as `act`.
    pub delegation: Option<Delegation>,
}

impl SessionHolder {
    /// The claims of an access token for this holder.
    pub fn claims(&self, issuer: &str, ttl_seconds: u64) -> AccessClaims {
        let now = Utc::now().timestamp();
        if let Some(delegation) = self.delegation {
            return AccessClaims {
                iss: issuer.to_owned(),
                aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
                sub: AccessClaims::subject(TokenKind::Agent, Some(delegation.agent_id)),
                iat: now,
                exp: now + i64::try_from(ttl_seconds).unwrap_or(i64::MAX),
                jti: Uuid::new_v4(),
                kind: TokenKind::Agent,
                sid: Some(self.session_id),
                project: Some(ProjectId(delegation.project_id)),
                idp: None,
                recovery: false,
                instance_role: None,
                act: Some(Actor {
                    sub: AccessClaims::subject(TokenKind::User, Some(self.user_id)),
                }),
                scopes: vec![MCP_SCOPE.to_owned()],
            };
        }
        AccessClaims {
            iss: issuer.to_owned(),
            aud: ACCESS_TOKEN_AUDIENCE.to_owned(),
            sub: AccessClaims::subject(TokenKind::User, Some(self.user_id)),
            iat: now,
            exp: now + i64::try_from(ttl_seconds).unwrap_or(i64::MAX),
            jti: Uuid::new_v4(),
            kind: TokenKind::User,
            sid: Some(self.session_id),
            project: None,
            idp: Some(self.provider_id),
            recovery: false,
            instance_role: Some(self.instance_role),
            act: None,
            scopes: Vec::new(),
        }
    }
}

/// Why a session token was refused. Every refusal answers `invalid_grant`;
/// the reasons are for the log.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RefreshError {
    /// Not a session token, or no session has it.
    #[error("unknown session token")]
    Unknown,
    /// The session ended.
    #[error("the session ended")]
    Ended,
    /// A replaced token came back: the session is now revoked.
    #[error("a replaced session token was presented again")]
    Reused,
}

/// A new session token: the token, its prefix, and its hash.
fn new_token() -> (String, String, String) {
    let prefix = random_base62(AGENT_TOKEN_PREFIX_LENGTH);
    let (token, hash) = token_with_prefix(&prefix);
    (token, prefix, hash)
}

/// A token with a new secret under the prefix a session already has: the
/// prefix is how a refresh finds the session, so rotation keeps it.
fn token_with_prefix(prefix: &str) -> (String, String) {
    let token = format!(
        "{SESSION_TOKEN_MARKER}{prefix}_{}",
        random_base62(AGENT_TOKEN_SECRET_LENGTH)
    );
    let hash = hash_key(&token);
    (token, hash)
}

/// The prefix of a well-formed session token.
fn token_prefix(token: &str) -> Option<&str> {
    let (prefix, secret) = token.strip_prefix(SESSION_TOKEN_MARKER)?.split_once('_')?;
    let base62 = |part: &str, length| {
        part.len() == length && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    (base62(prefix, AGENT_TOKEN_PREFIX_LENGTH) && base62(secret, AGENT_TOKEN_SECRET_LENGTH))
        .then_some(prefix)
}

/// Starts a session for `user_id`, in the sign-in's transaction. Returns the
/// session token, shown to the client once.
pub async fn create(
    transaction: &mut Transaction<'_, Postgres>,
    policy: SessionPolicy,
    user_id: Uuid,
    provider_id: Uuid,
    user_agent: Option<&str>,
) -> Result<(String, Uuid), sqlx::Error> {
    insert(transaction, policy, user_id, provider_id, user_agent, None).await
}

/// What a connected client's session acts as, and how it came about.
#[derive(Clone, Copy, Debug)]
pub struct Grant<'a> {
    /// The agent whose tokens the session gets.
    pub agent_id: Uuid,
    /// The client that holds the session.
    pub client_id: &'a str,
    /// The authorization request the person approved.
    pub authorization_id: Uuid,
}

/// Starts a session of a connected client, which acts as the agent of
/// `grant` for `user_id`.
pub async fn create_delegated(
    transaction: &mut Transaction<'_, Postgres>,
    policy: SessionPolicy,
    user_id: Uuid,
    provider_id: Uuid,
    user_agent: Option<&str>,
    grant: Grant<'_>,
) -> Result<(String, Uuid), sqlx::Error> {
    insert(
        transaction,
        policy,
        user_id,
        provider_id,
        user_agent,
        Some((grant.agent_id, grant.client_id, grant.authorization_id)),
    )
    .await
}

async fn insert(
    transaction: &mut Transaction<'_, Postgres>,
    policy: SessionPolicy,
    user_id: Uuid,
    provider_id: Uuid,
    user_agent: Option<&str>,
    delegation: Option<(Uuid, &str, Uuid)>,
) -> Result<(String, Uuid), sqlx::Error> {
    let (token, prefix, hash) = new_token();
    let session_id = Uuid::new_v4();
    let now = Utc::now();
    let expires_at = now + policy.max_lifetime;
    sqlx::query(
        "INSERT INTO sessions
            (id, user_id, provider_id, prefix, token_hash, user_agent, idle_expires_at, expires_at,
             agent_id, oauth_client_id, oauth_authorization_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(session_id)
    .bind(user_id)
    .bind(provider_id)
    .bind(prefix)
    .bind(hash)
    .bind(user_agent.map(|agent| agent.chars().take(256).collect::<String>()))
    .bind((now + policy.idle_timeout).min(expires_at))
    .bind(expires_at)
    .bind(delegation.map(|(agent, _, _)| agent))
    .bind(delegation.map(|(_, client, _)| client))
    .bind(delegation.map(|(_, _, authorization)| authorization))
    .execute(&mut **transaction)
    .await?;
    Ok((token, session_id))
}

#[derive(FromRow)]
struct SessionRow {
    id: Uuid,
    user_id: Uuid,
    provider_id: Uuid,
    token_hash: String,
    previous_token_hash: Option<String>,
    idle_expires_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
    in_grace: bool,
    status: String,
    deleted_at: Option<DateTime<Utc>>,
    instance_role: String,
    agent_id: Option<Uuid>,
    oauth_client_id: Option<String>,
    agent_project_id: Option<Uuid>,
    agent_owner_id: Option<Uuid>,
    agent_disabled_at: Option<DateTime<Utc>>,
    agent_deleted_at: Option<DateTime<Utc>>,
}

impl SessionRow {
    fn is_ended(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_some()
            || self.idle_expires_at <= now
            || self.expires_at <= now
            || self.status != "active"
            || self.deleted_at.is_some()
            || !self.agent_usable()
    }

    /// Whether the agent a connected client acts as is still there, still
    /// enabled, and still the person's: a session without an agent has
    /// nothing to lose.
    fn agent_usable(&self) -> bool {
        self.agent_id.is_none()
            || (self.agent_project_id.is_some()
                && self.agent_owner_id == Some(self.user_id)
                && self.agent_disabled_at.is_none()
                && self.agent_deleted_at.is_none())
    }

    fn holder(&self) -> SessionHolder {
        SessionHolder {
            session_id: self.id,
            user_id: self.user_id,
            provider_id: self.provider_id,
            instance_role: role(&self.instance_role),
            delegation: self
                .agent_id
                .zip(self.agent_project_id)
                .map(|(agent_id, project_id)| Delegation {
                    agent_id,
                    project_id,
                }),
        }
    }
}

fn same_hash(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}

/// Spends a session token for the next one. Returns the new token and who
/// it signs in. The token is `None` when the presented one was replaced less
/// than [`REUSE_GRACE`] ago: the caller gets an access token and keeps the
/// session token the other answer gave it.
pub async fn refresh(
    pool: &PgPool,
    policy: SessionPolicy,
    token: &str,
) -> Result<Result<(Option<String>, SessionHolder), RefreshError>, sqlx::Error> {
    let Some(prefix) = token_prefix(token) else {
        return Ok(Err(RefreshError::Unknown));
    };
    let presented = hash_key(token);
    let mut transaction = db::begin_change(pool, REFRESH_OPERATION, None).await?;
    let Some(session) = sqlx::query_as::<_, SessionRow>(
        "SELECT s.id, s.user_id, s.provider_id, s.token_hash, s.previous_token_hash,
                s.idle_expires_at, s.expires_at, s.revoked_at,
                (now() - s.refreshed_at) <= make_interval(secs => $2) AS in_grace,
                a.status, a.deleted_at, a.instance_role, s.agent_id, s.oauth_client_id,
                k.project_id AS agent_project_id, k.owner_id AS agent_owner_id,
                k.disabled_at AS agent_disabled_at, k.deleted_at AS agent_deleted_at
         FROM sessions s JOIN accounts a ON a.user_id = s.user_id
              LEFT JOIN known_agents k ON k.agent_id = s.agent_id
         WHERE s.prefix = $1 FOR UPDATE OF s",
    )
    .bind(prefix)
    .bind(REUSE_GRACE.as_secs_f64())
    .fetch_optional(&mut *transaction)
    .await?
    else {
        return Ok(Err(RefreshError::Unknown));
    };

    if !same_hash(&presented, &session.token_hash) {
        let reused = session
            .previous_token_hash
            .as_deref()
            .is_some_and(|previous| same_hash(&presented, previous));
        if !reused {
            return Ok(Err(RefreshError::Unknown));
        }
        // Two tabs, or a retry after a lost answer, present the token that
        // was replaced a moment ago. That is not a copy: answer with an
        // access token and no new session token, so the cookie the first
        // answer set stays the current one.
        if session.in_grace && !session.is_ended(Utc::now()) {
            return Ok(Ok((None, session.holder())));
        }
        if session.revoked_at.is_none() {
            sqlx::query(
                "UPDATE sessions SET revoked_at = now(), revoked_reason = 'reused' WHERE id = $1",
            )
            .bind(session.id)
            .execute(&mut *transaction)
            .await?;
            transaction.commit().await?;
            tracing::warn!(session = %session.id, "a replaced session token came back; the session is revoked");
        }
        return Ok(Err(RefreshError::Reused));
    }
    if session.is_ended(Utc::now()) {
        return Ok(Err(RefreshError::Ended));
    }

    let (next, hash) = token_with_prefix(prefix);
    sqlx::query(
        "UPDATE sessions
         SET token_hash = $2, previous_token_hash = token_hash, refreshed_at = now(),
             idle_expires_at = LEAST(now() + make_interval(secs => $3), expires_at)
         WHERE id = $1",
    )
    .bind(session.id)
    .bind(hash)
    .bind(policy.idle_timeout.num_seconds() as f64)
    .execute(&mut *transaction)
    .await?;
    // A client whose session is in use is not forgotten as unused.
    if let Some(client_id) = &session.oauth_client_id {
        sqlx::query(
            "UPDATE oauth_clients
             SET last_used_at = now(), expires_at = now() + make_interval(days => $2)
             WHERE client_id = $1",
        )
        .bind(client_id)
        .bind(crate::oauth::CLIENT_DAYS as i32)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(Ok((Some(next), session.holder())))
}

/// Ends the session of `token`, if any. Ending it twice changes nothing.
pub async fn logout(pool: &PgPool, token: &str) -> Result<(), sqlx::Error> {
    let Some(prefix) = token_prefix(token) else {
        return Ok(());
    };
    let mut transaction = db::begin_change(pool, LOGOUT_OPERATION, None).await?;
    // Only the current token ends a session: a stranger who knows a prefix
    // cannot sign someone out.
    sqlx::query(
        "UPDATE sessions SET revoked_at = now(), revoked_reason = 'logout'
         WHERE prefix = $1 AND token_hash = $2 AND revoked_at IS NULL",
    )
    .bind(prefix)
    .bind(hash_key(token))
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}

/// Ends every session of `user_id`, in the transaction that disables it.
pub async fn revoke_all(
    transaction: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE sessions SET revoked_at = now(), revoked_reason = 'account_disabled'
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// The stored name of an instance role.
pub(crate) fn role(stored: &str) -> InstanceRole {
    match stored {
        "admin" => InstanceRole::Admin,
        _ => InstanceRole::Member,
    }
}

#[cfg(test)]
mod tests {
    use super::{new_token, token_prefix};

    #[test]
    fn a_session_token_names_its_prefix() {
        let (token, prefix, hash) = new_token();
        assert!(token.starts_with("mis_"));
        assert_eq!(token_prefix(&token), Some(prefix.as_str()));
        assert_eq!(hash.len(), 64);
        assert_eq!(token_prefix("mag_Abcdefgh_x"), None);
        assert_eq!(token_prefix("mis_short_x"), None);
    }
}
