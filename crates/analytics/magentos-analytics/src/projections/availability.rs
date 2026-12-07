//! What runner hosts' slots were doing: `fact_availability`, one row per slot
//! of each availability report the control plane recorded. Reported facts:
//! placement never rests on them alone.

use async_trait::async_trait;
use magentos_contracts::{
    EventEnvelope, RUNNER_HOST_AVAILABILITY_REPORTED, RunnerHostAvailabilityReported,
};
use sqlx::{Postgres, Transaction};

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the slots' states.
pub struct Availability;

#[async_trait]
impl Projection for Availability {
    fn name(&self) -> &'static str {
        "availability"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == RUNNER_HOST_AVAILABILITY_REPORTED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let reported: RunnerHostAvailabilityReported = payload(event)?;
        for slot in &reported.slots {
            sqlx::query(
                "INSERT INTO fact_availability
                     (host_id, sequence, agent_id, project_id, at, state, task_id, busy_until)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT DO NOTHING",
            )
            .bind(reported.host_id.0)
            .bind(event.sequence)
            .bind(slot.agent_id.0)
            .bind(slot.project_id.0)
            .bind(reported.reported_at)
            .bind(if slot.task_id.is_some() {
                "busy"
            } else {
                "idle"
            })
            .bind(slot.task_id.map(|task| task.0))
            .bind(slot.busy_until)
            .execute(&mut **transaction)
            .await?;
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_availability")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
