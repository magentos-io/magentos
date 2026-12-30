//! `fact_attempt_loop`: the loop each attempt ran, one row per lease.

use async_trait::async_trait;
use magentos_contracts::{EventEnvelope, TASK_LOOP_SELECTED};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the loops of attempts.
pub struct AttemptLoops;

/// What the event says; the reasons and features are not kept.
#[derive(Deserialize)]
struct Selected {
    task_id: Uuid,
    lease_epoch: i64,
    #[serde(rename = "loop")]
    loop_name: String,
    #[serde(default)]
    revision: i64,
}

#[async_trait]
impl Projection for AttemptLoops {
    fn name(&self) -> &'static str {
        "attempt_loops"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == TASK_LOOP_SELECTED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        if event.event_type != TASK_LOOP_SELECTED {
            return Ok(());
        }
        let selected: Selected = payload(event)?;
        sqlx::query(
            "INSERT INTO fact_attempt_loop
                 (task_id, lease_epoch, loop_name, loop_revision, selected_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (task_id, lease_epoch) DO NOTHING",
        )
        .bind(selected.task_id)
        .bind(selected.lease_epoch)
        .bind(&selected.loop_name)
        .bind(selected.revision)
        .bind(event.time)
        .execute(&mut **transaction)
        .await?;
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_attempt_loop")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
