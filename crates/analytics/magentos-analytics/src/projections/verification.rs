//! `fact_verification`: what agents found when they tested and reviewed a
//! change. Only a test's final report is a fact: its progress is for people
//! watching. An event is immutable and its fact is keyed by it, so applying it
//! twice, or after another, writes the same row.

use async_trait::async_trait;
use magentos_contracts::EventEnvelope;
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the verification facts.
pub struct Verification;

const TESTED: &str = "io.magentos.change.test_recorded.v1";
const REVIEWED: &str = "io.magentos.change.agent_reviewed.v1";

#[derive(Deserialize)]
struct Tested {
    change_id: Uuid,
    task_id: Uuid,
    agent_id: Option<Uuid>,
    isolation: String,
    #[serde(default)]
    checks: Vec<Check>,
    #[serde(default)]
    done: bool,
}

#[derive(Deserialize)]
struct Check {
    status: String,
}

#[derive(Deserialize)]
struct Reviewed {
    change_id: Uuid,
    task_id: Uuid,
    agent_id: Option<Uuid>,
    approved: bool,
    #[serde(default)]
    findings: Vec<String>,
}

#[async_trait]
impl Projection for Verification {
    fn name(&self) -> &'static str {
        "verification"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == TESTED || event_type == REVIEWED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let (change_id, task_id, agent_id, kind, outcome, container, checks, failed, findings) =
            if event.event_type == TESTED {
                let tested: Tested = payload(event)?;
                if !tested.done {
                    return Ok(());
                }
                let failed = tested
                    .checks
                    .iter()
                    .filter(|c| c.status == "failed")
                    .count();
                let running = tested.checks.iter().any(|c| c.status == "running");
                let outcome = if failed > 0 || running || tested.checks.is_empty() {
                    "failed"
                } else {
                    "passed"
                };
                (
                    tested.change_id,
                    tested.task_id,
                    tested.agent_id,
                    "test",
                    outcome,
                    tested.isolation == "container",
                    tested.checks.len(),
                    failed,
                    0,
                )
            } else {
                let reviewed: Reviewed = payload(event)?;
                (
                    reviewed.change_id,
                    reviewed.task_id,
                    reviewed.agent_id,
                    "review",
                    if reviewed.approved {
                        "approved"
                    } else {
                        "rejected"
                    },
                    false,
                    0,
                    0,
                    reviewed.findings.len(),
                )
            };
        sqlx::query(
            "INSERT INTO fact_verification
                 (event_id, change_id, task_id, agent_id, kind, outcome, container,
                  checks, failed_checks, findings, reported_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(&event.id)
        .bind(change_id)
        .bind(task_id)
        .bind(agent_id)
        .bind(kind)
        .bind(outcome)
        .bind(container)
        .bind(i32::try_from(checks).unwrap_or(i32::MAX))
        .bind(i32::try_from(failed).unwrap_or(i32::MAX))
        .bind(i32::try_from(findings).unwrap_or(i32::MAX))
        .bind(event.time)
        .execute(&mut **transaction)
        .await?;
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_verification")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
