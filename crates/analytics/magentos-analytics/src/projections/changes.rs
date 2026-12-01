//! `fact_change`: one row per proposed change, with when it first reached
//! each status, and its latest status.

use async_trait::async_trait;
use magentos_contracts::EventEnvelope;
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps `fact_change`.
pub struct Changes;

#[derive(Deserialize)]
struct Proposed {
    id: Uuid,
    task_id: Uuid,
    proposed_by: Uuid,
    lease_epoch: i64,
    #[serde(default)]
    agent_harness: Option<String>,
    #[serde(default)]
    agent_model: Option<String>,
}

#[derive(Deserialize)]
struct Moved {
    change_id: Uuid,
    task_id: Uuid,
}

#[async_trait]
impl Projection for Changes {
    fn name(&self) -> &'static str {
        "changes"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        matches!(
            event_type,
            "io.magentos.change.proposed.v1"
                | "io.magentos.change.validating.v1"
                | "io.magentos.change.validated.v1"
                | "io.magentos.change.approved.v1"
                | "io.magentos.change.integrated.v1"
                | "io.magentos.change.stale.v1"
                | "io.magentos.change.rejected.v1"
        )
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let status = event
            .event_type
            .trim_start_matches("io.magentos.change.")
            .trim_end_matches(".v1");
        if status == "proposed" {
            let proposed: Proposed = payload(event)?;
            sqlx::query(
                "INSERT INTO fact_change
                     (change_id, task_id, agent_id, lease_epoch, harness, model, proposed_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (change_id) DO UPDATE
                 SET task_id = EXCLUDED.task_id, agent_id = EXCLUDED.agent_id,
                     lease_epoch = EXCLUDED.lease_epoch, harness = EXCLUDED.harness,
                     model = EXCLUDED.model, proposed_at = EXCLUDED.proposed_at",
            )
            .bind(proposed.id)
            .bind(proposed.task_id)
            .bind(proposed.proposed_by)
            .bind(proposed.lease_epoch)
            .bind(proposed.agent_harness)
            .bind(proposed.agent_model)
            .bind(event.time)
            .execute(&mut **transaction)
            .await?;
        } else {
            let moved: Moved = payload(event)?;
            // When the change first reached this status; an approval is a
            // review, not a status.
            let reached = match status {
                "validating" => "validating_at",
                "validated" => "validated_at",
                "approved" => "approved_at",
                _ => "ended_at",
            };
            sqlx::query(&format!(
                "INSERT INTO fact_change (change_id, task_id, {reached}) VALUES ($1, $2, $3)
                 ON CONFLICT (change_id) DO UPDATE
                 SET task_id = COALESCE(fact_change.task_id, EXCLUDED.task_id),
                     {reached} = LEAST(fact_change.{reached}, EXCLUDED.{reached})"
            ))
            .bind(moved.change_id)
            .bind(moved.task_id)
            .bind(event.time)
            .execute(&mut **transaction)
            .await?;
        }
        // Every change event's aggregate is the change.
        if status != "approved" {
            sqlx::query(
                "UPDATE fact_change SET status = $2, status_at = $3
                 WHERE change_id = $1 AND (status_at IS NULL OR status_at < $3)",
            )
            .bind(event.aggregateid)
            .bind(status)
            .bind(event.time)
            .execute(&mut **transaction)
            .await?;
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_change")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
