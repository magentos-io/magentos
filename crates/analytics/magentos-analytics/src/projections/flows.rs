//! `fact_flow_event`: what happened to each flow run, one row per event. An
//! event is immutable and its row is keyed by it, so applying it twice, or
//! after another, writes the same row.

use async_trait::async_trait;
use magentos_contracts::{
    EventEnvelope, FLOW_BLOCKED, FLOW_FINISHED, FLOW_STARTED, FLOW_STEP_ADVANCED, FlowRunResponse,
};
use sqlx::{Postgres, Transaction};

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the flow facts.
pub struct Flows;

/// The name a row keeps for an event type.
fn kind(event_type: &str) -> Option<&'static str> {
    match event_type {
        FLOW_STARTED => Some("started"),
        FLOW_STEP_ADVANCED => Some("step_advanced"),
        FLOW_BLOCKED => Some("blocked"),
        FLOW_FINISHED => Some("finished"),
        _ => None,
    }
}

#[async_trait]
impl Projection for Flows {
    fn name(&self) -> &'static str {
        "flows"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        kind(event_type).is_some()
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let Some(kind) = kind(&event.event_type) else {
            return Ok(());
        };
        let run: FlowRunResponse = payload(event)?;
        let scope = run.flow_scope.map(|scope| scope.scope.as_str().to_owned());
        // How long the run took, once it is over.
        let run_seconds = (kind == "finished").then(|| {
            (run.updated_at - run.created_at)
                .to_std()
                .map_or(0.0, |elapsed| elapsed.as_secs_f64())
        });
        sqlx::query(
            "INSERT INTO fact_flow_event
                 (event_id, run_id, task_id, event_type, flow, flow_scope, flow_revision,
                  step, step_id, attempt, status, run_seconds, occurred_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(&event.id)
        .bind(run.id)
        .bind(run.root_task_id.0)
        .bind(kind)
        .bind(&run.flow)
        .bind(scope)
        .bind(run.flow_revision)
        .bind(i32::try_from(run.step).unwrap_or(i32::MAX))
        .bind(&run.step_id)
        .bind(i32::try_from(run.attempt).unwrap_or(i32::MAX))
        .bind(
            serde_json::to_value(run.status)?
                .as_str()
                .unwrap_or("running"),
        )
        .bind(run_seconds)
        .bind(event.time)
        .execute(&mut **transaction)
        .await?;
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_flow_event")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
