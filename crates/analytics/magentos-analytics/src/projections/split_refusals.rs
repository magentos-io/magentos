//! `fact_split_refusal`: each split the API refused, one row per event. An
//! event is immutable and its row is keyed by it, so applying it twice, or
//! after another, writes the same row.

use async_trait::async_trait;
use magentos_contracts::{EventEnvelope, TASK_SPLIT_REFUSED};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the split refusals.
pub struct SplitRefusals;

/// What a refusal event says: the reason's text is not kept.
#[derive(Deserialize)]
struct Refusal {
    task_id: Uuid,
    #[serde(default)]
    agent_id: Option<Uuid>,
    kind: String,
}

#[async_trait]
impl Projection for SplitRefusals {
    fn name(&self) -> &'static str {
        "split_refusals"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == TASK_SPLIT_REFUSED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        if event.event_type != TASK_SPLIT_REFUSED {
            return Ok(());
        }
        let refusal: Refusal = payload(event)?;
        sqlx::query(
            "INSERT INTO fact_split_refusal (event_id, task_id, agent_id, kind, occurred_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(&event.id)
        .bind(refusal.task_id)
        .bind(refusal.agent_id)
        .bind(&refusal.kind)
        .bind(event.time)
        .execute(&mut **transaction)
        .await?;
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_split_refusal")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
