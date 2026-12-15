//! `fact_skill_delivery`: which skills, at which versions, were handed to
//! which task's agent. An event is immutable and its rows are keyed by it, so
//! applying it twice, or after another, writes the same rows.

use async_trait::async_trait;
use magentos_contracts::{EventEnvelope, SKILL_DELIVERED, SkillDelivered};
use sqlx::{Postgres, Transaction};

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the skill facts.
pub struct Skills;

#[async_trait]
impl Projection for Skills {
    fn name(&self) -> &'static str {
        "skills"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == SKILL_DELIVERED
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let delivered: SkillDelivered = payload(event)?;
        for skill in &delivered.skills {
            let scope = serde_json::to_value(skill.scope)?;
            sqlx::query(
                "INSERT INTO fact_skill_delivery
                     (event_id, skill_id, task_id, lease_epoch, skill, version, scope, delivered_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (event_id, skill_id) DO NOTHING",
            )
            .bind(&event.id)
            .bind(skill.skill_id)
            .bind(delivered.task_id.0)
            .bind(delivered.lease_epoch)
            .bind(&skill.name)
            .bind(skill.version)
            .bind(scope.as_str().unwrap_or("project"))
            .bind(event.time)
            .execute(&mut **transaction)
            .await?;
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_skill_delivery")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}
