//! `fact_guardrail_evaluation` and `fact_guardrail_node`: what guardrails
//! decided for a task at a moment, and what every node of every tree found.
//!
//! An event is immutable and its facts are keyed by it, so applying it twice,
//! or after another, writes the same rows.

use async_trait::async_trait;
use magentos_contracts::{EventEnvelope, GuardrailEvaluated, GuardrailVerdict, NodeVerdict};
use sqlx::{Postgres, Transaction};

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the guardrail facts.
pub struct Guardrails;

const EVALUATED: &str = "io.magentos.guardrail.evaluated.v1";

#[async_trait]
impl Projection for Guardrails {
    fn name(&self) -> &'static str {
        "guardrails"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == EVALUATED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let evaluated: GuardrailEvaluated = payload(event)?;
        let verdict = match evaluated.decision.verdict {
            GuardrailVerdict::Allow => "allow",
            GuardrailVerdict::Warn { .. } => "warn",
            GuardrailVerdict::Require { .. } => "require",
            GuardrailVerdict::Deny { .. } => "deny",
        };
        let moment = serde_json::to_value(evaluated.moment)?;
        sqlx::query(
            "INSERT INTO fact_guardrail_evaluation (event_id, task_id, moment, verdict, evaluated_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(&event.id)
        .bind(evaluated.task_id.0)
        .bind(moment.as_str().unwrap_or("propose"))
        .bind(verdict)
        .bind(event.time)
        .execute(&mut **transaction)
        .await?;
        for rule in &evaluated.decision.rules {
            if !rule.evaluated {
                continue;
            }
            for node in &rule.nodes {
                let result = match node.result {
                    NodeVerdict::Matched => "matched",
                    NodeVerdict::NotMatched => "not_matched",
                    NodeVerdict::Skipped => "skipped",
                };
                sqlx::query(
                    "INSERT INTO fact_guardrail_node
                         (event_id, guardrail, node_path, node_kind, result, applied)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (event_id, guardrail, node_path) DO NOTHING",
                )
                .bind(&event.id)
                .bind(&rule.name)
                .bind(&node.path)
                .bind(&node.kind)
                .bind(result)
                .bind(rule.applied)
                .execute(&mut **transaction)
                .await?;
            }
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_guardrail_node, fact_guardrail_evaluation")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
