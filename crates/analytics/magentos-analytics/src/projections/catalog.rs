//! Dimensions: projects, repositories, tasks, and agents, by what their
//! events say. Only names and the links between them are kept.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use magentos_contracts::{DeleteResourceResponse, EventEnvelope, ResourceKind};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps the dimension tables.
pub struct Catalog;

#[derive(Deserialize)]
struct Named {
    id: Uuid,
    #[serde(default)]
    project_id: Option<Uuid>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct Moved {
    repository_id: Uuid,
    project_id: Uuid,
}

#[derive(Deserialize)]
struct Task {
    id: Uuid,
    repository_id: Uuid,
    priority: i32,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct Agent {
    id: Uuid,
    project_id: Uuid,
    /// Absent once the agent is erased.
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    harness: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    disabled_at: Option<DateTime<Utc>>,
}

#[async_trait]
impl Projection for Catalog {
    fn name(&self) -> &'static str {
        "catalog"
    }

    fn version(&self) -> i32 {
        // 2: records when tasks are deleted, for the queue.
        2
    }

    fn reads(&self, event_type: &str) -> bool {
        matches!(
            event_type,
            "io.magentos.project.created.v1"
                | "io.magentos.project.updated.v1"
                | "io.magentos.repository.created.v1"
                | "io.magentos.repository.updated.v1"
                | "io.magentos.repository.moved.v1"
                | "io.magentos.task.created.v1"
                | "io.magentos.task.updated.v1"
                | "io.magentos.agent.created.v1"
                | "io.magentos.agent.updated.v1"
                | "io.magentos.agent.disabled.v1"
                | "io.magentos.resource.deleted.v1"
        )
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        let time = event.time;
        match event.event_type.as_str() {
            "io.magentos.project.created.v1" | "io.magentos.project.updated.v1" => {
                let project: Named = payload(event)?;
                sqlx::query(
                    "INSERT INTO dim_project (project_id, name, updated_at) VALUES ($1, $2, $3)
                     ON CONFLICT (project_id) DO UPDATE
                     SET name = EXCLUDED.name, updated_at = EXCLUDED.updated_at
                     WHERE dim_project.updated_at < EXCLUDED.updated_at",
                )
                .bind(project.id)
                .bind(project.name)
                .bind(time)
                .execute(&mut **transaction)
                .await?;
            }
            "io.magentos.repository.created.v1" | "io.magentos.repository.updated.v1" => {
                let repository: Named = payload(event)?;
                upsert_repository(
                    transaction,
                    repository.id,
                    repository.project_id,
                    repository.name,
                    time,
                )
                .await?;
            }
            "io.magentos.repository.moved.v1" => {
                let moved: Moved = payload(event)?;
                upsert_repository(
                    transaction,
                    moved.repository_id,
                    Some(moved.project_id),
                    None,
                    time,
                )
                .await?;
            }
            "io.magentos.task.created.v1" | "io.magentos.task.updated.v1" => {
                let task: Task = payload(event)?;
                sqlx::query(
                    "INSERT INTO dim_task (task_id, repository_id, priority, created_at, updated_at)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (task_id) DO UPDATE
                     SET repository_id = EXCLUDED.repository_id, priority = EXCLUDED.priority,
                         created_at = EXCLUDED.created_at, updated_at = EXCLUDED.updated_at
                     WHERE dim_task.updated_at < EXCLUDED.updated_at",
                )
                .bind(task.id)
                .bind(task.repository_id)
                .bind(task.priority)
                .bind(task.created_at)
                .bind(time)
                .execute(&mut **transaction)
                .await?;
            }
            "io.magentos.resource.deleted.v1" => {
                let deleted: DeleteResourceResponse = payload(event)?;
                if deleted.resource == ResourceKind::Task {
                    // A deletion may arrive before the creation, which then
                    // fills the rest: its row is older than any event.
                    sqlx::query(
                        "INSERT INTO dim_task (task_id, updated_at, deleted_at)
                         VALUES ($1, '-infinity', $2)
                         ON CONFLICT (task_id) DO UPDATE
                         SET deleted_at = LEAST(dim_task.deleted_at, EXCLUDED.deleted_at)",
                    )
                    .bind(deleted.id)
                    .bind(time)
                    .execute(&mut **transaction)
                    .await?;
                }
            }
            _ => {
                let agent: Agent = payload(event)?;
                sqlx::query(
                    "INSERT INTO dim_agent_version
                         (agent_id, valid_from, project_id, name, harness, model, disabled_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)
                     ON CONFLICT (agent_id, valid_from) DO NOTHING",
                )
                .bind(agent.id)
                .bind(time)
                .bind(agent.project_id)
                .bind(agent.name)
                .bind(agent.harness)
                .bind(agent.model)
                .bind(agent.disabled_at)
                .execute(&mut **transaction)
                .await?;
            }
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE dim_project, dim_repository, dim_task, dim_agent_version")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}

/// Records what a repository event says, keeping per field the newest value:
/// a move names the project only.
async fn upsert_repository(
    transaction: &mut Transaction<'_, Postgres>,
    repository_id: Uuid,
    project_id: Option<Uuid>,
    name: Option<String>,
    time: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO dim_repository (repository_id, project_id, name, updated_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (repository_id) DO UPDATE
         SET project_id = CASE WHEN dim_repository.updated_at < EXCLUDED.updated_at
                               THEN COALESCE(EXCLUDED.project_id, dim_repository.project_id)
                               ELSE COALESCE(dim_repository.project_id, EXCLUDED.project_id) END,
             name = CASE WHEN dim_repository.updated_at < EXCLUDED.updated_at
                         THEN COALESCE(EXCLUDED.name, dim_repository.name)
                         ELSE COALESCE(dim_repository.name, EXCLUDED.name) END,
             updated_at = GREATEST(dim_repository.updated_at, EXCLUDED.updated_at)",
    )
    .bind(repository_id)
    .bind(project_id)
    .bind(name)
    .bind(time)
    .execute(&mut **transaction)
    .await
    .map(|_| ())
}
