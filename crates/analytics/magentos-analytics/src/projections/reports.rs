//! What runners report: `fact_phase`, `fact_check_run`, and `fact_usage`,
//! one row per report, keyed by the agent that sent it and the id it gave;
//! and `fact_phase_started`, the phase each attempt last started.

use async_trait::async_trait;
use magentos_contracts::{
    ATTEMPT_CHECK_REPORTED, ATTEMPT_PHASE_REPORTED, ATTEMPT_PHASE_STARTED, ATTEMPT_USAGE_REPORTED,
    CheckReported, EventEnvelope, PhaseReported, PhaseStarted, UsageReported,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the reported facts.
pub struct Reports;

/// The resource-name prefix of an agent, which sends its reports as their
/// CloudEvents `source`.
pub const AGENT_SOURCE_PREFIX: &str = "mrn:io.magentos:agent:";

#[async_trait]
impl Projection for Reports {
    fn name(&self) -> &'static str {
        "reports"
    }

    fn version(&self) -> i32 {
        // 2: records the phase each attempt started.
        2
    }

    fn reads(&self, event_type: &str) -> bool {
        matches!(
            event_type,
            ATTEMPT_PHASE_REPORTED
                | ATTEMPT_PHASE_STARTED
                | ATTEMPT_CHECK_REPORTED
                | ATTEMPT_USAGE_REPORTED
        )
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        // The ingest route names the sender; an erased one is a random id.
        let agent = event
            .source
            .strip_prefix(AGENT_SOURCE_PREFIX)
            .and_then(|id| Uuid::parse_str(id).ok());
        let (Some(agent), Ok(event_id)) = (agent, Uuid::parse_str(&event.id)) else {
            return Err(ProjectionError::Payload(serde::de::Error::custom(
                "a report names its agent as its source and has a UUID for an id",
            )));
        };
        match event.event_type.as_str() {
            ATTEMPT_PHASE_REPORTED => {
                let phase: PhaseReported = payload(event)?;
                let name = serde_json::to_value(phase.phase)?;
                sqlx::query(
                    "INSERT INTO fact_phase
                         (agent_id, event_id, task_id, lease_epoch, phase, started_at, ended_at,
                          succeeded)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT DO NOTHING",
                )
                .bind(agent)
                .bind(event_id)
                .bind(phase.task_id.0)
                .bind(phase.lease_epoch)
                .bind(name.as_str())
                .bind(phase.started_at)
                .bind(phase.ended_at)
                .bind(phase.succeeded)
                .execute(&mut **transaction)
                .await?;
            }
            ATTEMPT_PHASE_STARTED => {
                let started: PhaseStarted = payload(event)?;
                let name = serde_json::to_value(started.phase)?;
                // Starts arrive in any order: the latest counts.
                sqlx::query(
                    "INSERT INTO fact_phase_started
                         (task_id, lease_epoch, agent_id, phase, started_at)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (task_id, lease_epoch) DO UPDATE
                     SET agent_id = EXCLUDED.agent_id, phase = EXCLUDED.phase,
                         started_at = EXCLUDED.started_at
                     WHERE fact_phase_started.started_at < EXCLUDED.started_at",
                )
                .bind(started.task_id.0)
                .bind(started.lease_epoch)
                .bind(agent)
                .bind(name.as_str())
                .bind(started.started_at)
                .execute(&mut **transaction)
                .await?;
            }
            ATTEMPT_CHECK_REPORTED => {
                let check: CheckReported = payload(event)?;
                sqlx::query(
                    "INSERT INTO fact_check_run
                         (agent_id, event_id, task_id, lease_epoch, name, started_at, ended_at,
                          passed)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT DO NOTHING",
                )
                .bind(agent)
                .bind(event_id)
                .bind(check.task_id.0)
                .bind(check.lease_epoch)
                .bind(check.name)
                .bind(check.started_at)
                .bind(check.ended_at)
                .bind(check.passed)
                .execute(&mut **transaction)
                .await?;
            }
            _ => {
                let usage: UsageReported = payload(event)?;
                let tokens = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
                sqlx::query(
                    "INSERT INTO fact_usage
                         (agent_id, event_id, task_id, lease_epoch, model, input_tokens,
                          output_tokens, cache_read_tokens, cache_write_tokens, at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                     ON CONFLICT DO NOTHING",
                )
                .bind(agent)
                .bind(event_id)
                .bind(usage.task_id.0)
                .bind(usage.lease_epoch)
                .bind(usage.model)
                .bind(tokens(usage.input_tokens))
                .bind(tokens(usage.output_tokens))
                .bind(tokens(usage.cache_read_tokens))
                .bind(tokens(usage.cache_write_tokens))
                .bind(usage.at)
                .execute(&mut **transaction)
                .await?;
            }
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_phase, fact_check_run, fact_usage, fact_phase_started")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
