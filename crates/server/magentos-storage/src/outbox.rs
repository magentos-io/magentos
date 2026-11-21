//! Delivery of outbox rows to the worker.
//!
//! Every event is queued once per destination. A worker claims due rows in a
//! short transaction that raises `attempts` and sets `claimed_until` to the end
//! of its visibility timeout, commits, and only then does the work, outside any
//! transaction. It settles a row (complete, retry, or dead-letter) only while
//! `claimed_until` is in the future in database time and `attempts` still
//! equals the value the claim returned. Every settlement clears
//! `claimed_until`, so a worker whose claim lapsed, was taken over, or was
//! already settled can never settle the row again.

use std::time::Duration;

use chrono::{DateTime, Utc};
use magentos_contracts::Mrn;
use sqlx::{FromRow, types::Json};
use uuid::Uuid;

use crate::{StorageError, Store};

const OUTBOX_CLAIM_OPERATION: &str = "outbox.claim";
const OUTBOX_COMPLETE_OPERATION: &str = "outbox.complete";
const OUTBOX_RETRY_OPERATION: &str = "outbox.retry";
const OUTBOX_POSTPONE_OPERATION: &str = "outbox.postpone";
const OUTBOX_DEAD_LETTER_OPERATION: &str = "outbox.dead_letter";
/// Longest error message kept in `outbox.last_error`, in characters.
const MAX_ERROR_LENGTH: usize = 2048;
/// Rows a settlement may touch: the delivery's own, and only while its claim
/// is live.
const LIVE_CLAIM: &str = "id = $1 AND attempts = $2 AND claimed_until > now()
    AND published_at IS NULL AND dead_lettered_at IS NULL";

/// Consumer an outbox row is queued for.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum OutboxDestination {
    /// The durable event bus: every event, published to NATS JetStream by the
    /// worker when it is given a NATS server.
    EventBus,
    /// The worker that integrates proposed changes.
    Integration,
}

impl OutboxDestination {
    /// Returns the stable persisted name, inside the `io.magentos` namespace.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EventBus => "io.magentos.event_bus",
            Self::Integration => "io.magentos.integration",
        }
    }
}

/// Identifier of one outbox row: one event queued for one destination.
///
/// It stays the same across redeliveries, so handlers derive their
/// idempotency keys from it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DeliveryId(pub Uuid);

impl DeliveryId {
    /// Resource name of the delivery, `mrn:io.magentos:delivery:{uuid}`.
    pub fn mrn(self) -> Mrn {
        Mrn::new("delivery", self.0)
    }
}

/// The event an outbox row carries.
#[derive(Clone, Debug)]
pub struct OutboxEvent {
    /// Position of the event in the global event history.
    pub id: i64,
    /// Kind of aggregate the event belongs to, such as `change`.
    pub aggregate_type: String,
    /// Aggregate the event belongs to.
    pub aggregate_id: Uuid,
    /// Position of the event in its aggregate's history.
    pub sequence: i64,
    /// Versioned event name, such as `io.magentos.change.proposed.v1`.
    pub event_type: String,
    /// Event body.
    pub payload: serde_json::Value,
    /// When the event was recorded.
    pub created_at: DateTime<Utc>,
}

/// An outbox row claimed by one worker.
///
/// Only storage creates one, so the attempt number that fences the claim
/// cannot be forged.
#[derive(Clone, Debug)]
pub struct OutboxDelivery {
    /// The claimed row.
    pub id: DeliveryId,
    /// The event to deliver.
    pub event: OutboxEvent,
    attempt: i32,
}

impl OutboxDelivery {
    /// How many times the row has been claimed, this claim included.
    pub fn attempt(&self) -> u32 {
        self.attempt.unsigned_abs()
    }
}

#[derive(FromRow)]
struct DeliveryRow {
    id: Uuid,
    attempts: i32,
    event_id: i64,
    aggregate_type: String,
    aggregate_id: Uuid,
    sequence: i64,
    event_type: String,
    payload: Json<serde_json::Value>,
    created_at: DateTime<Utc>,
}

impl From<DeliveryRow> for OutboxDelivery {
    fn from(row: DeliveryRow) -> Self {
        Self {
            id: DeliveryId(row.id),
            attempt: row.attempts,
            event: OutboxEvent {
                id: row.event_id,
                aggregate_type: row.aggregate_type,
                aggregate_id: row.aggregate_id,
                sequence: row.sequence,
                event_type: row.event_type,
                payload: row.payload.0,
                created_at: row.created_at,
            },
        }
    }
}

impl Store {
    /// Claims up to `limit` due rows of `destination` whose event type is in
    /// `event_types`, oldest first, for `visibility`.
    ///
    /// Rows locked by a concurrent claim are skipped, so two workers never
    /// receive the same row at once. A row whose claim lapses becomes due again
    /// and is redelivered with a higher attempt number. Rows of other event
    /// types are left untouched for a worker that handles them.
    pub async fn claim_outbox(
        &self,
        destination: OutboxDestination,
        event_types: &[&str],
        limit: u32,
        visibility: Duration,
    ) -> Result<Vec<OutboxDelivery>, StorageError> {
        if event_types.is_empty() {
            return Ok(Vec::new());
        }
        self.claim_due(destination, Some(event_types), limit, visibility)
            .await
    }

    /// Claims up to `limit` due rows of `destination`, whatever their event
    /// type, like [`claim_outbox`](Self::claim_outbox).
    ///
    /// For a destination that takes every event, such as the event bus.
    pub async fn claim_every_outbox_event(
        &self,
        destination: OutboxDestination,
        limit: u32,
        visibility: Duration,
    ) -> Result<Vec<OutboxDelivery>, StorageError> {
        self.claim_due(destination, None, limit, visibility).await
    }

    /// Claims due rows of `destination`, of `event_types` only when given.
    async fn claim_due(
        &self,
        destination: OutboxDestination,
        event_types: Option<&[&str]>,
        limit: u32,
        visibility: Duration,
    ) -> Result<Vec<OutboxDelivery>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut transaction = self.begin_change(OUTBOX_CLAIM_OPERATION).await?;
        let rows = sqlx::query_as::<_, DeliveryRow>(
            "WITH due AS (
                 SELECT pending.id
                 FROM outbox pending
                 JOIN events event ON event.id = pending.event_id
                 WHERE pending.destination = $1
                   AND ($2::text[] IS NULL OR event.event_type = ANY($2))
                   AND pending.published_at IS NULL
                   AND pending.dead_lettered_at IS NULL
                   AND pending.next_attempt_at <= now()
                 ORDER BY pending.next_attempt_at, pending.event_id
                 LIMIT $3
                 FOR UPDATE OF pending SKIP LOCKED
             )
             UPDATE outbox claimed
             SET attempts = claimed.attempts + 1,
                 claimed_until = now() + make_interval(secs => $4::double precision),
                 next_attempt_at = now() + make_interval(secs => $4::double precision)
             FROM due, events event
             WHERE claimed.id = due.id AND event.id = claimed.event_id
             RETURNING claimed.id, claimed.attempts, event.id AS event_id,
                       event.aggregate_type, event.aggregate_id, event.sequence,
                       event.event_type, event.payload, event.created_at",
        )
        .bind(destination.as_str())
        .bind(event_types)
        .bind(i64::from(limit))
        .bind(visibility.as_secs_f64())
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let mut deliveries: Vec<OutboxDelivery> = rows.into_iter().map(Into::into).collect();
        deliveries.sort_by_key(|delivery| delivery.event.id);
        Ok(deliveries)
    }

    /// Marks a claimed row delivered.
    ///
    /// Fails with [`StorageError::DeliveryClaimLost`] once the claim has lapsed
    /// or another worker has claimed the row again.
    pub async fn complete_outbox(&self, delivery: &OutboxDelivery) -> Result<(), StorageError> {
        self.settle_outbox(
            OUTBOX_COMPLETE_OPERATION,
            delivery,
            &format!(
                "UPDATE outbox
                 SET published_at = now(), claimed_until = NULL, last_error = NULL
                 WHERE {LIVE_CLAIM}"
            ),
            None,
            None,
        )
        .await
    }

    /// Releases a claimed row for another attempt after `delay`, recording why
    /// this attempt failed.
    ///
    /// Fails like [`complete_outbox`](Self::complete_outbox) when the claim is lost.
    pub async fn retry_outbox(
        &self,
        delivery: &OutboxDelivery,
        delay: Duration,
        error: &str,
    ) -> Result<(), StorageError> {
        self.settle_outbox(
            OUTBOX_RETRY_OPERATION,
            delivery,
            &format!(
                "UPDATE outbox
                 SET next_attempt_at = now() + make_interval(secs => $4::double precision),
                     claimed_until = NULL,
                     last_error = $3
                 WHERE {LIVE_CLAIM}"
            ),
            Some(error),
            Some(delay),
        )
        .await
    }

    /// Releases a claimed row for another look after `delay`, because what it
    /// waits for outside has not happened yet, such as checks still running.
    ///
    /// Unlike [`retry_outbox`](Self::retry_outbox), the claim is given back:
    /// waiting never brings a row closer to the dead letters.
    ///
    /// Fails like [`complete_outbox`](Self::complete_outbox) when the claim is lost.
    pub async fn postpone_outbox(
        &self,
        delivery: &OutboxDelivery,
        delay: Duration,
    ) -> Result<(), StorageError> {
        self.settle_outbox(
            OUTBOX_POSTPONE_OPERATION,
            delivery,
            &format!(
                "UPDATE outbox
                 SET next_attempt_at = now() + make_interval(secs => $3::double precision),
                     attempts = attempts - 1,
                     claimed_until = NULL,
                     last_error = NULL
                 WHERE {LIVE_CLAIM}"
            ),
            None,
            Some(delay),
        )
        .await
    }

    /// Gives up on a claimed row: it is never claimed again.
    ///
    /// Fails like [`complete_outbox`](Self::complete_outbox) when the claim is lost.
    pub async fn dead_letter_outbox(
        &self,
        delivery: &OutboxDelivery,
        error: &str,
    ) -> Result<(), StorageError> {
        self.settle_outbox(
            OUTBOX_DEAD_LETTER_OPERATION,
            delivery,
            &format!(
                "UPDATE outbox
                 SET dead_lettered_at = now(), claimed_until = NULL, last_error = $3
                 WHERE {LIVE_CLAIM}"
            ),
            Some(error),
            None,
        )
        .await
    }

    async fn settle_outbox(
        &self,
        operation: &str,
        delivery: &OutboxDelivery,
        statement: &str,
        error: Option<&str>,
        delay: Option<Duration>,
    ) -> Result<(), StorageError> {
        let mut transaction = self.begin_change(operation).await?;
        let mut query = sqlx::query(statement)
            .bind(delivery.id.0)
            .bind(delivery.attempt);
        if let Some(error) = error {
            query = query.bind(truncate_error(error));
        }
        if let Some(delay) = delay {
            query = query.bind(delay.as_secs_f64());
        }
        let settled = query.execute(&mut *transaction).await?.rows_affected();
        if settled != 1 {
            return Err(StorageError::DeliveryClaimLost);
        }
        transaction.commit().await?;
        Ok(())
    }
}

/// Keeps at most [`MAX_ERROR_LENGTH`] characters of an error message.
fn truncate_error(error: &str) -> &str {
    error
        .char_indices()
        .nth(MAX_ERROR_LENGTH)
        .map_or(error, |(end, _)| &error[..end])
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{DeliveryId, MAX_ERROR_LENGTH, OutboxDestination, truncate_error};

    #[test]
    fn destinations_live_in_the_io_magentos_namespace() {
        for destination in [OutboxDestination::EventBus, OutboxDestination::Integration] {
            assert!(destination.as_str().starts_with("io.magentos."));
        }
    }

    #[test]
    fn a_delivery_is_named_by_its_mrn() {
        let id = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();

        assert_eq!(
            DeliveryId(id).mrn().as_str(),
            "mrn:io.magentos:delivery:00000000-0000-4000-8000-000000000001"
        );
    }

    #[test]
    fn long_errors_are_truncated_on_a_character_boundary() {
        let error = "é".repeat(MAX_ERROR_LENGTH + 10);

        assert_eq!(truncate_error(&error).chars().count(), MAX_ERROR_LENGTH);
        assert_eq!(truncate_error("short"), "short");
    }
}
