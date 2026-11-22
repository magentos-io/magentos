//! Projections: how events become facts.
//!
//! A projection reads the events of some types and writes the facts of its
//! own tables, in the transaction that records the event, so a fact never
//! exists without its event nor an event without its facts. Its `VERSION`
//! says when the code changed what it writes: a projection whose stored
//! version differs is rebuilt from `raw_events`.
//!
//! Delivery is at least once and in no guaranteed order, so a projection
//! must give the same facts whatever the order of the events it reads: it
//! upserts by key, and keeps per field the value of the latest event. One
//! that cannot says so with [`Projection::ordered`], and is then applied in
//! each aggregate's `sequence` order only.

use async_trait::async_trait;
use magentos_contracts::EventEnvelope;
use sqlx::{Postgres, Transaction};
use thiserror::Error;

/// Why a projection could not apply an event.
#[derive(Debug, Error)]
pub enum ProjectionError {
    /// The database failed: the event is applied again later.
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    /// The event's payload does not hold what its type promises.
    #[error("the payload is not valid: {0}")]
    Payload(#[from] serde_json::Error),
}

/// Turns events into facts.
#[async_trait]
pub trait Projection: Send + Sync {
    /// Its name, which `projection_state` records.
    fn name(&self) -> &'static str;

    /// The version of what it writes; bumping it rebuilds its facts.
    fn version(&self) -> i32;

    /// Whether it reads events of `event_type`.
    fn reads(&self, event_type: &str) -> bool;

    /// Whether it needs each aggregate's events in `sequence` order.
    fn ordered(&self) -> bool {
        false
    }

    /// Applies one event, in the transaction that records it.
    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError>;

    /// Deletes every fact it wrote, before a rebuild.
    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error>;
}
