//! Erasure: when a resource is deleted, nothing kept here may still name it.
//!
//! Its identifier is replaced everywhere, in recorded events, facts, and
//! dimensions, by a random one, and the names it carried are cleared. Counts
//! and durations stay true, and its facts still group together, but nothing
//! links them back to the resource.

use async_trait::async_trait;
use magentos_contracts::{DeleteResourceResponse, EventEnvelope};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Erases deleted resources.
pub struct Erasure;

/// Every column of the derived tables that holds a resource identifier.
const IDENTIFIERS: [(&str, &str); 41] = [
    ("fact_skill_delivery", "task_id"),
    ("fact_guardrail_evaluation", "task_id"),
    ("fact_availability", "agent_id"),
    ("fact_availability", "host_id"),
    ("fact_availability", "project_id"),
    ("fact_availability", "task_id"),
    ("fact_attempt", "task_id"),
    ("fact_attempt", "project_id"),
    ("fact_attempt", "repository_id"),
    ("fact_attempt", "agent_id"),
    ("fact_attempt", "change_id"),
    ("fact_change", "change_id"),
    ("fact_change", "task_id"),
    ("fact_change", "agent_id"),
    ("dim_project", "project_id"),
    ("dim_repository", "repository_id"),
    ("dim_repository", "project_id"),
    ("dim_task", "task_id"),
    ("dim_task", "repository_id"),
    ("dim_agent_version", "agent_id"),
    ("dim_agent_version", "project_id"),
    ("fact_task_requeue", "task_id"),
    ("fact_phase", "task_id"),
    ("fact_phase", "agent_id"),
    ("fact_check_run", "task_id"),
    ("fact_check_run", "agent_id"),
    ("fact_usage", "task_id"),
    ("fact_usage", "agent_id"),
    ("fact_point", "agent_id"),
    ("fact_point", "project_id"),
    ("bi_grants", "project_id"),
    ("rollup_attempts_hour", "project_id"),
    ("rollup_attempts_hour", "repository_id"),
    ("rollup_attempts_hour", "agent_id"),
    ("rollup_changes_hour", "project_id"),
    ("rollup_changes_hour", "repository_id"),
    ("rollup_changes_hour", "agent_id"),
    ("rollup_queue_hour", "project_id"),
    ("rollup_queue_hour", "repository_id"),
    ("projection_positions", "aggregate_id"),
    ("raw_events", "aggregate_id"),
];

/// Fields a resource's own events carry that a person wrote.
const WRITTEN: [&str; 4] = ["name", "title", "description", "git_remote_url"];

#[async_trait]
impl Projection for Erasure {
    fn name(&self) -> &'static str {
        "erasure"
    }

    fn version(&self) -> i32 {
        1
    }

    fn reads(&self, event_type: &str) -> bool {
        event_type == "io.magentos.resource.deleted.v1"
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let deleted: DeleteResourceResponse = payload(event)?;
        let first =
            sqlx::query("INSERT INTO erasures (event_id) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(&event.id)
                .execute(&mut **transaction)
                .await?
                .rows_affected()
                == 1;
        if !first {
            return Ok(());
        }
        erase(transaction, deleted.id).await?;
        Ok(())
    }

    /// Erasures are never undone: a rebuild keeps them.
    async fn reset(&self, _transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        Ok(())
    }
}

/// Replaces `id` by a random identifier everywhere, and clears the names
/// that came with it.
async fn erase(transaction: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<(), sqlx::Error> {
    let pseudonym = Uuid::new_v4();
    for table in ["dim_project", "dim_repository"] {
        let key = if table == "dim_project" {
            "project_id"
        } else {
            "repository_id"
        };
        sqlx::query(&format!("UPDATE {table} SET name = NULL WHERE {key} = $1"))
            .bind(id)
            .execute(&mut **transaction)
            .await?;
    }
    sqlx::query("UPDATE dim_agent_version SET name = NULL WHERE agent_id = $1")
        .bind(id)
        .execute(&mut **transaction)
        .await?;
    sqlx::query(
        "UPDATE raw_events
         SET data = replace(data::text, $1::text, $2::text)::jsonb
                    - CASE WHEN aggregate_id = $1 THEN $3::text[] ELSE '{}'::text[] END,
             subject = replace(subject, $1::text, $2::text),
             -- A runner's reports carry its agent as their source.
             source = replace(source, $1::text, $2::text)
         WHERE aggregate_id = $1
            OR data::text LIKE '%' || $1::text || '%'
            OR source LIKE '%' || $1::text || '%'",
    )
    .bind(id)
    .bind(pseudonym)
    .bind(&WRITTEN[..])
    .execute(&mut **transaction)
    .await?;
    for (table, column) in IDENTIFIERS {
        sqlx::query(&format!(
            "UPDATE {table} SET {column} = $2 WHERE {column} = $1"
        ))
        .bind(id)
        .bind(pseudonym)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}
