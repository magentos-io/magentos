//! The analytics service's own events, published to the control plane's
//! stream as the identity service publishes its own.
//!
//! A change writes its event to the `outbox` in its own transaction. The
//! publisher claims a batch in a short transaction, publishes outside any
//! transaction, then marks what JetStream stored. A publisher that stops
//! midway leaves its claim to lapse, and another publishes those rows again:
//! the message id, `analytics-<aggregate id>-<sequence>`, lets JetStream drop
//! the repeat within its duplicate window. It does not use the position,
//! which a recreated database numbers from 1 again.
//!
//! The service also consumes `io.magentos.>`, so it reads its own events
//! back into `raw_events`; no projection reads them.

use std::time::Duration;

use async_nats::jetstream::{self, message::PublishMessage};
use chrono::{DateTime, Utc};
use magentos_contracts::{ANALYTICS_EVENT_SOURCE, EventEnvelope};
use serde::Serialize;
use sqlx::{FromRow, PgPool, Postgres, Transaction, types::Json};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{config::EventSettings, db};

/// Operation the change log attributes publishing to.
const PUBLISH_OPERATION: &str = "outbox.publish";
/// How many events one round claims.
const BATCH_SIZE: i64 = 100;
/// How long a claim lasts: longer than publishing a batch takes.
const CLAIM_SECONDS: f64 = 60.0;
/// How long to wait when there was nothing to publish, or after a failure.
const IDLE_DELAY: Duration = Duration::from_secs(1);
const RETRY_DELAY: Duration = Duration::from_secs(5);

/// Writes an event to the outbox, in the transaction of the change it
/// announces.
pub async fn enqueue(
    transaction: &mut Transaction<'_, Postgres>,
    event_type: &str,
    aggregate_type: &str,
    aggregate_id: Uuid,
    sequence: i64,
    payload: &impl Serialize,
) -> Result<(), sqlx::Error> {
    let payload =
        serde_json::to_value(payload).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query(
        "INSERT INTO outbox (event_type, aggregate_type, aggregate_id, sequence, payload)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(event_type)
    .bind(aggregate_type)
    .bind(aggregate_id)
    .bind(sequence)
    .bind(Json(payload))
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// An event claimed for publishing.
#[derive(FromRow)]
struct Pending {
    position: i64,
    event_type: String,
    aggregate_type: String,
    aggregate_id: Uuid,
    sequence: i64,
    payload: Json<serde_json::Value>,
    created_at: DateTime<Utc>,
}

/// The envelope of an analytics event: its own source, so its `id` needs to
/// be unique only among the analytics service's events.
pub fn envelope(
    position: i64,
    event_type: &str,
    aggregate_type: &str,
    aggregate_id: Uuid,
    sequence: i64,
    time: DateTime<Utc>,
    data: serde_json::Value,
) -> EventEnvelope {
    let mut envelope = EventEnvelope::new(
        position,
        event_type,
        aggregate_type,
        aggregate_id,
        sequence,
        time,
        data,
    );
    envelope.source = ANALYTICS_EVENT_SOURCE.to_owned();
    envelope
}

/// Publishes the outbox until `shutdown` turns `true`, reconnecting after a
/// failure. Events wait in the outbox while NATS is away.
pub async fn publish(pool: PgPool, settings: EventSettings, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            result = publish_until_failure(&pool, &settings) => {
                if let Err(error) = result {
                    tracing::warn!(%error, "publishing analytics events failed; retrying");
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
        tokio::select! {
            () = tokio::time::sleep(RETRY_DELAY) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return;
                }
            }
        }
    }
}

async fn publish_until_failure(
    pool: &PgPool,
    settings: &EventSettings,
) -> Result<(), async_nats::Error> {
    let client = async_nats::connect(&settings.url).await?;
    let jetstream = jetstream::new(client);
    loop {
        if publish_batch(pool, &jetstream).await? == 0 {
            tokio::time::sleep(IDLE_DELAY).await;
        }
    }
}

/// Publishes one claimed batch; returns how many events JetStream stored.
pub async fn publish_batch(
    pool: &PgPool,
    jetstream: &jetstream::Context,
) -> Result<usize, async_nats::Error> {
    let mut transaction = db::begin_change(pool, PUBLISH_OPERATION, None).await?;
    let mut pending = sqlx::query_as::<_, Pending>(
        "UPDATE outbox SET claimed_until = now() + make_interval(secs => $2),
                           attempts = attempts + 1
         WHERE position IN (
             SELECT position FROM outbox
             WHERE published_at IS NULL AND (claimed_until IS NULL OR claimed_until < now())
             ORDER BY position LIMIT $1 FOR UPDATE SKIP LOCKED
         )
         RETURNING position, event_type, aggregate_type, aggregate_id, sequence, payload,
                   created_at",
    )
    .bind(BATCH_SIZE)
    .bind(CLAIM_SECONDS)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    // An aggregate's events are published in order.
    pending.sort_by_key(|event| event.position);
    let mut published = Vec::with_capacity(pending.len());
    for event in pending {
        let envelope = envelope(
            event.position,
            &event.event_type,
            &event.aggregate_type,
            event.aggregate_id,
            event.sequence,
            event.created_at,
            event.payload.0,
        );
        let message = PublishMessage::build()
            .payload(serde_json::to_vec(&envelope)?.into())
            .message_id(format!(
                "analytics-{}-{}",
                event.aggregate_id, event.sequence
            ));
        let stored = jetstream
            .send_publish(event.event_type, message)
            .await?
            .await;
        if let Err(error) = stored {
            tracing::warn!(%error, position = event.position, "JetStream did not store an analytics event");
            break;
        }
        published.push(event.position);
    }

    if !published.is_empty() {
        let mut transaction = db::begin_change(pool, PUBLISH_OPERATION, None).await?;
        sqlx::query("UPDATE outbox SET published_at = now() WHERE position = ANY($1)")
            .bind(&published)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
    }
    Ok(published.len())
}
