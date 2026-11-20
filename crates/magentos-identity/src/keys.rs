//! The keys that sign access tokens, and their rotation.
//!
//! One key signs at a time: the newest whose `signs_from` has passed. A key
//! is published in the JWKS from the moment it is created, and created
//! [`KeyPolicy::lead`] before it signs, so every verifier's cache, refreshed
//! at least every five minutes, holds it before the first token it signs.
//! Once a newer key signs, the older one stays published for
//! [`KeyPolicy::grace`], until the last token it signed has expired, and is
//! then deleted.
//!
//! Every replica rotates on its own timer. A transaction-scoped advisory lock
//! makes them take turns, and each one rereads the keys under it, so two
//! replicas never create two keys for one turn.

use std::{sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use magentos_auth_token::{SignError, SigningKey};
use sqlx::{PgPool, types::Json};
use thiserror::Error;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{
    db,
    secrets::{SealedSecret, SecretBox, SecretError},
};

/// Operation the rotation's writes are tagged with.
const ROTATE_OPERATION: &str = "signing_keys.rotate";
/// Lock key that serializes rotations across replicas.
const ROTATION_LOCK: &str = "io.magentos.identity.signing_keys";
/// How long before it signs a new key is published. Verifiers refresh their
/// cache at least every five minutes.
const PUBLICATION_LEAD: Duration = Duration::from_secs(10 * 60);
/// Clock difference and cache delay tolerated beyond a token's lifetime.
const VERIFIER_SLACK: Duration = Duration::from_secs(90);

/// Why the keys could not be read, created, or used.
#[derive(Debug, Error)]
pub enum KeyError {
    /// The database failed.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    /// A stored key does not open with the root key, or could not be sealed.
    #[error("a signing key could not be sealed or opened: {0}")]
    Secret(#[from] SecretError),
    /// A key could not be built.
    #[error(transparent)]
    Sign(#[from] SignError),
    /// No key signs yet, which rotation prevents.
    #[error("no signing key is active")]
    NoActiveKey,
}

/// When keys are created and dropped.
#[derive(Clone, Copy, Debug)]
pub struct KeyPolicy {
    /// How long one key signs before the next takes over.
    pub rotation: Duration,
    /// How long before it signs a key is published.
    pub lead: Duration,
    /// How long a replaced key stays published.
    pub grace: Duration,
}

impl KeyPolicy {
    /// The policy for tokens that last `access_token_ttl`.
    pub fn new(rotation: Duration, access_token_ttl: Duration) -> Self {
        Self {
            rotation,
            lead: PUBLICATION_LEAD,
            grace: access_token_ttl + VERIFIER_SLACK,
        }
    }
}

/// A key's place in the rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slot {
    signs_from: DateTime<Utc>,
}

/// What a rotation must do, decided from the keys' start times alone.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// Nothing is due.
    Keep,
    /// Create a key that signs from this time.
    Create(DateTime<Utc>),
}

/// Decides whether a new key is due. `slots` are sorted oldest first.
fn plan(slots: &[Slot], now: DateTime<Utc>, policy: KeyPolicy) -> Plan {
    let lead = chrono::Duration::from_std(policy.lead).unwrap_or(chrono::Duration::MAX);
    let rotation = chrono::Duration::from_std(policy.rotation).unwrap_or(chrono::Duration::MAX);
    if slots.iter().any(|slot| slot.signs_from > now) {
        // The next key is already published and waiting.
        return Plan::Keep;
    }
    match slots.last() {
        // The first key signs at once: no verifier has cached anything yet.
        None => Plan::Create(now),
        Some(current) => {
            let handover = current.signs_from.checked_add_signed(rotation);
            match handover {
                Some(handover) if handover - lead <= now => Plan::Create(handover.max(now + lead)),
                _ => Plan::Keep,
            }
        }
    }
}

struct Ring {
    signing: Arc<SigningKey>,
    published: Vec<serde_json::Value>,
}

/// The keys of this replica, reloaded after every rotation.
pub struct KeyRing {
    pool: PgPool,
    secrets: SecretBox,
    policy: KeyPolicy,
    ring: RwLock<Ring>,
}

impl KeyRing {
    /// Rotates as needed and loads the keys.
    pub async fn load(
        pool: PgPool,
        secrets: SecretBox,
        policy: KeyPolicy,
    ) -> Result<Self, KeyError> {
        rotate(&pool, &secrets, policy).await?;
        let ring = read(&pool, &secrets).await?;
        Ok(Self {
            pool,
            secrets,
            policy,
            ring: RwLock::new(ring),
        })
    }

    /// Creates a key if one is due, drops expired ones, and reloads.
    pub async fn rotate(&self) -> Result<(), KeyError> {
        rotate(&self.pool, &self.secrets, self.policy).await?;
        *self.ring.write().await = read(&self.pool, &self.secrets).await?;
        Ok(())
    }

    /// The key that signs now.
    pub async fn signing_key(&self) -> Arc<SigningKey> {
        self.ring.read().await.signing.clone()
    }

    /// Every published public key, as a JWKS document.
    pub async fn jwks(&self) -> serde_json::Value {
        serde_json::json!({ "keys": self.ring.read().await.published })
    }
}

async fn rotate(pool: &PgPool, secrets: &SecretBox, policy: KeyPolicy) -> Result<(), KeyError> {
    let mut transaction = db::begin_change(pool, ROTATE_OPERATION, None).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(ROTATION_LOCK)
        .execute(&mut *transaction)
        .await?;
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *transaction)
        .await?;
    let slots: Vec<Slot> =
        sqlx::query_scalar("SELECT signs_from FROM signing_keys ORDER BY signs_from")
            .fetch_all(&mut *transaction)
            .await?
            .into_iter()
            .map(|signs_from| Slot { signs_from })
            .collect();

    if let Plan::Create(signs_from) = plan(&slots, now, policy) {
        let key = SigningKey::generate(Uuid::new_v4().simple().to_string())?;
        let sealed = secrets.seal(&key.secret_bytes())?;
        sqlx::query(
            "INSERT INTO signing_keys (kid, public_jwk, secret_ciphertext, secret_nonce,
                                       wrapped_key, wrapping_nonce, key_version, signs_from)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(key.kid())
        .bind(Json(key.public_jwk()))
        .bind(&sealed.ciphertext)
        .bind(&sealed.nonce)
        .bind(&sealed.wrapped_key)
        .bind(&sealed.wrapping_nonce)
        .bind(&sealed.key_version)
        .bind(signs_from)
        .execute(&mut *transaction)
        .await?;
        tracing::info!(kid = key.kid(), %signs_from, "created a signing key");
    }

    // A key replaced longer ago than the grace period signed nothing that is
    // still valid.
    let dropped = sqlx::query(
        "DELETE FROM signing_keys old
         WHERE EXISTS (
             SELECT 1 FROM signing_keys newer
             WHERE newer.signs_from > old.signs_from
               AND newer.signs_from <= now() - make_interval(secs => $1::double precision)
         )",
    )
    .bind(policy.grace.as_secs_f64())
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    if dropped > 0 {
        tracing::info!(
            dropped,
            "dropped signing keys whose tokens have all expired"
        );
    }
    transaction.commit().await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    kid: String,
    public_jwk: Json<serde_json::Value>,
    secret_ciphertext: Vec<u8>,
    secret_nonce: Vec<u8>,
    wrapped_key: Vec<u8>,
    wrapping_nonce: Vec<u8>,
    key_version: String,
    signing: bool,
}

async fn read(pool: &PgPool, secrets: &SecretBox) -> Result<Ring, KeyError> {
    let rows = sqlx::query_as::<_, KeyRow>(
        "SELECT kid, public_jwk, secret_ciphertext, secret_nonce, wrapped_key,
                wrapping_nonce, key_version, signs_from <= now() AS signing
         FROM signing_keys ORDER BY signs_from",
    )
    .fetch_all(pool)
    .await?;
    let current = rows
        .iter()
        .rev()
        .find(|row| row.signing)
        .ok_or(KeyError::NoActiveKey)?;
    let secret = secrets.open(&SealedSecret {
        ciphertext: current.secret_ciphertext.clone(),
        nonce: current.secret_nonce.clone(),
        wrapped_key: current.wrapped_key.clone(),
        wrapping_nonce: current.wrapping_nonce.clone(),
        key_version: current.key_version.clone(),
    })?;
    let secret: [u8; 32] = secret
        .try_into()
        .map_err(|_| KeyError::Secret(SecretError::Crypto))?;
    Ok(Ring {
        signing: Arc::new(SigningKey::from_secret_bytes(current.kid.clone(), &secret)?),
        published: rows.into_iter().map(|row| row.public_jwk.0).collect(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chrono::{DateTime, TimeZone, Utc};

    use super::{KeyPolicy, Plan, Slot, plan};

    const DAY: i64 = 24 * 60 * 60;

    fn policy() -> KeyPolicy {
        KeyPolicy::new(Duration::from_secs(30 * 86_400), Duration::from_secs(300))
    }

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_800_000_000 + seconds, 0).unwrap()
    }

    fn slots(starts: &[i64]) -> Vec<Slot> {
        starts
            .iter()
            .map(|start| Slot {
                signs_from: at(*start),
            })
            .collect()
    }

    #[test]
    fn the_first_key_signs_at_once() {
        assert_eq!(plan(&[], at(0), policy()), Plan::Create(at(0)));
    }

    #[test]
    fn a_key_is_kept_until_its_successor_is_due_for_publication() {
        assert_eq!(plan(&slots(&[0]), at(DAY), policy()), Plan::Keep);
    }

    #[test]
    fn the_successor_is_published_ahead_of_the_handover() {
        let handover = 30 * DAY;
        let lead = 10 * 60;

        assert_eq!(
            plan(&slots(&[0]), at(handover - lead), policy()),
            Plan::Create(at(handover))
        );
        // Once it waits, nothing more is created.
        assert_eq!(
            plan(&slots(&[0, handover]), at(handover - 1), policy()),
            Plan::Keep
        );
    }

    #[test]
    fn after_downtime_the_successor_still_gets_its_lead() {
        let now = 90 * DAY;

        assert_eq!(
            plan(&slots(&[0]), at(now), policy()),
            Plan::Create(at(now + 10 * 60))
        );
    }

    #[test]
    fn the_grace_outlasts_an_access_token() {
        assert_eq!(policy().grace, Duration::from_secs(300 + 90));
    }
}
