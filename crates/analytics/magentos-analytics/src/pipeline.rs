//! The one path every event takes, whatever its source: normalize, lift to
//! the current version, check, record once, and project, in one transaction.

use std::sync::Arc;

use magentos_contracts::{EventEnvelope, Trust};
use sqlx::{PgPool, types::Json};
use thiserror::Error;

use crate::{
    contract::{self, Upcaster},
    db,
    projection::{Projection, ProjectionError},
    runtime,
};

/// Operation the change log attributes applied events to.
const APPLY_OPERATION: &str = "events.apply";

/// What became of an event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Applied {
    /// Recorded and projected.
    New,
    /// Already recorded: a redelivery, or read from another source too.
    Repeat,
    /// Refused and kept in `dead_events`.
    DeadLettered,
}

/// Why an event could not be applied now; it should be tried again.
#[derive(Debug, Error)]
#[error(transparent)]
pub struct ApplyError(#[from] pub sqlx::Error);

/// Applies events to the analytics database.
#[derive(Clone)]
pub struct Pipeline {
    pool: PgPool,
    projections: Arc<Vec<Arc<dyn Projection>>>,
    upcasters: Arc<Vec<Box<dyn Upcaster>>>,
}

impl Pipeline {
    /// A pipeline that feeds `projections`.
    pub fn new(pool: PgPool, projections: Vec<Arc<dyn Projection>>) -> Self {
        Self {
            pool,
            projections: Arc::new(projections),
            upcasters: Arc::new(Vec::new()),
        }
    }

    /// Also lifts old versions of event types with `upcasters`.
    pub fn with_upcasters(mut self, upcasters: Vec<Box<dyn Upcaster>>) -> Self {
        self.upcasters = Arc::new(upcasters);
        self
    }

    /// The analytics database.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The projections it feeds.
    pub fn projections(&self) -> &[Arc<dyn Projection>] {
        &self.projections
    }

    /// Applies `event`, which its source vouches for with `trust`, once.
    ///
    /// An event refused by its contract, or by a projection that finds its
    /// payload invalid, is dead-lettered rather than retried: it would fail
    /// again. Only a database failure asks for a retry.
    pub async fn apply(&self, event: EventEnvelope, trust: Trust) -> Result<Applied, ApplyError> {
        let mut event = event;
        contract::normalize(&mut event);
        let event = contract::upcast(event, &self.upcasters);
        if let Err(reason) = contract::check(&event) {
            return self.dead_letter(&event, &reason).await;
        }
        // The bus carries what services witnessed; a report arriving there
        // would pass for observed.
        if trust == Trust::Observed && contract::reported(&event.event_type) {
            let reason = "runners report through POST /analytics/v1/events only";
            return self.dead_letter(&event, reason).await;
        }

        let mut transaction = db::begin_change(&self.pool, APPLY_OPERATION, None).await?;
        let recorded = sqlx::query(
            "INSERT INTO raw_events
                 (source, id, event_type, subject, aggregate_type, aggregate_id, sequence,
                  time, trust, data)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             ON CONFLICT (source, id) DO NOTHING",
        )
        .bind(&event.source)
        .bind(&event.id)
        .bind(&event.event_type)
        .bind(&event.subject)
        .bind(&event.aggregatetype)
        .bind(event.aggregateid)
        .bind(event.sequence)
        .bind(event.time)
        .bind(trust_name(trust))
        .bind(Json(&event.data))
        .execute(&mut *transaction)
        .await?
        .rows_affected()
            == 1;
        if !recorded {
            return Ok(Applied::Repeat);
        }

        for projection in self.projections.iter() {
            if !projection.reads(&event.event_type) {
                continue;
            }
            match runtime::project(&mut transaction, projection.as_ref(), &event).await {
                Ok(()) => {}
                Err(ProjectionError::Database(error)) => return Err(error.into()),
                Err(ProjectionError::Payload(error)) => {
                    drop(transaction);
                    let reason = format!("{} refused it: {error}", projection.name());
                    return self.dead_letter(&event, &reason).await;
                }
            }
        }
        transaction.commit().await?;
        Ok(Applied::New)
    }

    /// Keeps a message that is not even a CloudEvent, under the id its
    /// transport gave it.
    pub async fn dead_letter_message(
        &self,
        source: &str,
        id: &str,
        reason: &str,
        body: &[u8],
    ) -> Result<(), ApplyError> {
        let body = serde_json::from_slice::<serde_json::Value>(body).ok();
        self.record_dead(source, id, None, reason, body.as_ref())
            .await
    }

    async fn dead_letter(
        &self,
        event: &EventEnvelope,
        reason: &str,
    ) -> Result<Applied, ApplyError> {
        tracing::error!(id = %event.id, event_type = %event.event_type, reason, "dead-lettering an event");
        let body = serde_json::to_value(event).ok();
        self.record_dead(
            &event.source,
            &event.id,
            Some(&event.event_type),
            reason,
            body.as_ref(),
        )
        .await?;
        Ok(Applied::DeadLettered)
    }

    async fn record_dead(
        &self,
        source: &str,
        id: &str,
        event_type: Option<&str>,
        reason: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(), ApplyError> {
        let mut transaction = db::begin_change(&self.pool, "events.dead_letter", None).await?;
        sqlx::query(
            "INSERT INTO dead_events (source, id, event_type, reason, body)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (source, id) DO UPDATE
             SET reason = EXCLUDED.reason, body = EXCLUDED.body, received_at = now()",
        )
        .bind(source)
        .bind(id)
        .bind(event_type)
        .bind(reason)
        .bind(body.map(Json))
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}

/// How `trust` is stored.
pub fn trust_name(trust: Trust) -> &'static str {
    match trust {
        Trust::Observed => "observed",
        Trust::Reported => "reported",
    }
}
