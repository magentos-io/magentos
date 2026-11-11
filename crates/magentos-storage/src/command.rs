//! Transactional command execution shared by every mutation.
//!
//! A command runs inside one PostgreSQL transaction that also records the
//! idempotency key, the audit events, and their outbox rows, so a mutation and
//! its durable side records commit or roll back together.

use magentos_contracts::UserId;
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{StorageError, Store, change_log::current_principal, outbox::OutboxDestination};

const IDEMPOTENCY_TTL_HOURS: i32 = 24;

/// Audit event appended to an aggregate's history by a successful command.
pub(crate) struct NewEvent {
    aggregate_type: &'static str,
    aggregate_id: Uuid,
    event_type: &'static str,
    payload: serde_json::Value,
    destinations: Vec<OutboxDestination>,
}

impl NewEvent {
    /// Builds an event whose payload is the JSON form of `payload`, queued
    /// for the event bus.
    ///
    /// `event_type` is `io.magentos.<aggregate>.<event>.v<n>`; the database
    /// refuses any other namespace.
    pub(crate) fn new(
        aggregate_type: &'static str,
        aggregate_id: Uuid,
        event_type: &'static str,
        payload: &impl Serialize,
    ) -> Result<Self, StorageError> {
        Ok(Self {
            aggregate_type,
            aggregate_id,
            event_type,
            payload: serde_json::to_value(payload)?,
            destinations: vec![OutboxDestination::EventBus],
        })
    }

    /// Also queues the event for `destination`.
    pub(crate) fn also_to(mut self, destination: OutboxDestination) -> Self {
        if !self.destinations.contains(&destination) {
            self.destinations.push(destination);
        }
        self
    }
}

/// Event payload that records which user the caller claimed to act as.
#[derive(Serialize)]
pub(crate) struct Audited<'a, T> {
    actor: Option<UserId>,
    #[serde(flatten)]
    record: &'a T,
}

impl<'a, T> Audited<'a, T> {
    /// Pairs a record with the caller-selected user.
    pub(crate) fn new(actor: Option<UserId>, record: &'a T) -> Self {
        Self { actor, record }
    }
}

/// Result of a command body: the durable response and the events it produced.
pub(crate) struct Executed<T> {
    pub(crate) response: T,
    pub(crate) events: Vec<NewEvent>,
}

/// Places a caller's key in the namespace of the current principal.
///
/// Without it, an agent replaying another agent's key would receive that
/// agent's stored response, lease epoch included. Calls without a principal,
/// such as tests and maintenance code, share one namespace.
fn namespaced_key(idempotency_key: &str) -> String {
    let namespace = current_principal().map_or_else(
        || "unattributed".to_owned(),
        |principal| principal.idempotency_namespace(),
    );
    format!("{namespace}:{idempotency_key}")
}

/// Hashes the logical input of a command so key reuse can be detected.
pub(crate) fn request_hash(scope: &str, input: &impl Serialize) -> Result<String, StorageError> {
    let mut digest = Sha256::new();
    digest.update(scope.as_bytes());
    digest.update([0]);
    digest.update(serde_json::to_vec(input)?);
    Ok(format!("{:x}", digest.finalize()))
}

impl Store {
    /// Runs `execute` once per `(scope, key)` and replays its stored response
    /// on repeats.
    ///
    /// Concurrent calls with the same key are serialized by a transaction-level
    /// advisory lock, so the loser observes the winner's committed result.
    /// Failed commands are rolled back and leave no idempotency record.
    pub(crate) async fn run_command<T, F>(
        &self,
        scope: &'static str,
        idempotency_key: &str,
        request_hash: &str,
        response_status: i16,
        execute: F,
    ) -> Result<T, StorageError>
    where
        T: Serialize + DeserializeOwned,
        F: AsyncFnOnce(&mut Transaction<'_, Postgres>) -> Result<Executed<T>, StorageError>,
    {
        let idempotency_key = &namespaced_key(idempotency_key);
        let mut transaction = self.begin_change(scope).await?;

        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("{scope}:{idempotency_key}"))
            .execute(&mut *transaction)
            .await?;

        if let Some(response) =
            find_replay::<T>(&mut transaction, scope, idempotency_key, request_hash).await?
        {
            transaction.commit().await?;
            return Ok(response);
        }

        let Executed { response, events } = execute(&mut transaction).await?;
        for event in &events {
            append_event(&mut transaction, event).await?;
        }

        sqlx::query(
            "INSERT INTO idempotency_keys
                (scope, key, request_hash, response_status, response_body, expires_at)
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(hours => $6))",
        )
        .bind(scope)
        .bind(idempotency_key)
        .bind(request_hash)
        .bind(response_status)
        .bind(Json(&response))
        .bind(IDEMPOTENCY_TTL_HOURS)
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;
        Ok(response)
    }
}

/// Returns the stored response for a repeated command, rejecting key reuse
/// with different input. Expired records are discarded.
async fn find_replay<T: DeserializeOwned>(
    transaction: &mut Transaction<'_, Postgres>,
    scope: &str,
    idempotency_key: &str,
    request_hash: &str,
) -> Result<Option<T>, StorageError> {
    sqlx::query(
        "DELETE FROM idempotency_keys WHERE scope = $1 AND key = $2 AND expires_at <= now()",
    )
    .bind(scope)
    .bind(idempotency_key)
    .execute(&mut **transaction)
    .await?;

    let record = sqlx::query_as::<_, (String, Json<serde_json::Value>)>(
        "SELECT request_hash, response_body FROM idempotency_keys WHERE scope = $1 AND key = $2",
    )
    .bind(scope)
    .bind(idempotency_key)
    .fetch_optional(&mut **transaction)
    .await?;

    replay_from_record(record, request_hash)
}

/// Interprets a stored idempotency record against the hash of the current request.
fn replay_from_record<T: DeserializeOwned>(
    record: Option<(String, Json<serde_json::Value>)>,
    request_hash: &str,
) -> Result<Option<T>, StorageError> {
    match record {
        Some((stored_hash, Json(response))) if stored_hash == request_hash => {
            Ok(Some(serde_json::from_value(response)?))
        }
        Some(_) => Err(StorageError::IdempotencyKeyReused),
        None => Ok(None),
    }
}

impl Store {
    /// Returns the stored response of a command that already ran under this key,
    /// without running anything.
    ///
    /// For callers that must do work outside the transaction before a command
    /// and should skip it on a repeat. The command still replays authoritatively
    /// inside [`run_command`](Self::run_command); this lookup only saves the work.
    /// Expired records are ignored and a key used with other input is rejected.
    pub(crate) async fn stored_response<T: DeserializeOwned>(
        &self,
        scope: &str,
        idempotency_key: &str,
        request_hash: &str,
    ) -> Result<Option<T>, StorageError> {
        let record = sqlx::query_as::<_, (String, Json<serde_json::Value>)>(
            "SELECT request_hash, response_body FROM idempotency_keys
             WHERE scope = $1 AND key = $2 AND expires_at > now()",
        )
        .bind(scope)
        .bind(namespaced_key(idempotency_key))
        .fetch_optional(&self.pool)
        .await?;
        replay_from_record(record, request_hash)
    }
}

/// Appends an event to its aggregate history and queues it in the outbox,
/// once per destination.
///
/// Callers hold a lock on the aggregate (or create it), so per-aggregate
/// sequence numbers cannot race.
pub(crate) async fn append_event(
    transaction: &mut Transaction<'_, Postgres>,
    event: &NewEvent,
) -> Result<(), StorageError> {
    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events (aggregate_type, aggregate_id, sequence, event_type, payload)
         SELECT $1::text, $2::uuid, COALESCE(MAX(sequence), 0) + 1, $3::text, $4::jsonb
         FROM events WHERE aggregate_type = $1 AND aggregate_id = $2
         RETURNING id",
    )
    .bind(event.aggregate_type)
    .bind(event.aggregate_id)
    .bind(event.event_type)
    .bind(Json(&event.payload))
    .fetch_one(&mut **transaction)
    .await?;

    for destination in &event.destinations {
        sqlx::query("INSERT INTO outbox (id, event_id, destination) VALUES ($1, $2, $3)")
            .bind(Uuid::new_v4())
            .bind(event_id)
            .bind(destination.as_str())
            .execute(&mut **transaction)
            .await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::request_hash;

    #[test]
    fn hash_is_deterministic() {
        let input = json!({"name": "alpha"});

        assert_eq!(
            request_hash("projects.create", &input).unwrap(),
            request_hash("projects.create", &input).unwrap()
        );
    }

    #[test]
    fn hash_changes_with_input() {
        assert_ne!(
            request_hash("projects.create", &json!({"name": "alpha"})).unwrap(),
            request_hash("projects.create", &json!({"name": "beta"})).unwrap()
        );
    }

    #[test]
    fn hash_changes_with_scope() {
        let input = json!({"name": "alpha"});

        assert_ne!(
            request_hash("projects.create", &input).unwrap(),
            request_hash("tasks.create", &input).unwrap()
        );
    }

    #[test]
    fn scope_and_input_boundaries_cannot_collide() {
        assert_ne!(
            request_hash("a", &"bc").unwrap(),
            request_hash("ab", &"c").unwrap()
        );
    }

    #[test]
    fn hash_is_a_sha256_hex_digest() {
        let hash = request_hash("projects.create", &json!({})).unwrap();

        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}
