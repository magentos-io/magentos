//! Placement policies: how each project wants its ready tasks matched to
//! runner slots, kept in versions.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    PlacementPolicy, PlacementPolicyResponse, ProjectId, UserId, validate_placement_policy,
};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    project_exists,
};

const PLACEMENT_POLICY_SET_SCOPE: &str = "placement_policies.set";

impl Store {
    /// Sets project `project_id`'s placement policy, as a new version unless
    /// it equals the latest one, which is then returned as it is.
    pub async fn set_placement_policy(
        &self,
        project_id: ProjectId,
        policy: PlacementPolicy,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<PlacementPolicyResponse, StorageError> {
        validate_placement_policy(&policy).map_err(StorageError::InvalidRequest)?;
        if !project_exists(&self.pool, project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        let hash = request_hash(PLACEMENT_POLICY_SET_SCOPE, &(project_id, &policy))?;
        self.run_command(
            PLACEMENT_POLICY_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                // One writer per project at a time, so versions never collide.
                sqlx::query("SELECT 1 FROM projects WHERE id = $1 FOR UPDATE")
                    .bind(project_id.0)
                    .execute(&mut **transaction)
                    .await?;
                if let Some(latest) = latest(transaction, project_id).await?
                    && latest.policy == policy
                {
                    return Ok(Executed {
                        response: latest,
                        events: Vec::new(),
                    });
                }
                let row: PolicyRow = sqlx::query_as(
                    "INSERT INTO placement_policies (project_id, version, policy, defined_by)
                     SELECT $1, COALESCE(max(version), 0) + 1, $2, $3
                     FROM placement_policies WHERE project_id = $1
                     RETURNING version, policy, defined_by, defined_at",
                )
                .bind(project_id.0)
                .bind(Json(&policy))
                .bind(actor.map(|actor| actor.0))
                .fetch_one(&mut **transaction)
                .await?;
                let response = row.into_response(project_id);
                let event = NewEvent::new(
                    "project",
                    project_id.0,
                    "io.magentos.project.placement_policy_set.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Project `project_id`'s latest placement policy, or the defaults as
    /// version 0 when it never set one.
    pub async fn get_placement_policy(
        &self,
        project_id: ProjectId,
    ) -> Result<PlacementPolicyResponse, StorageError> {
        if !project_exists(&self.pool, project_id.0).await? {
            return Err(StorageError::ProjectNotFound);
        }
        let mut transaction = self.begin_read().await?;
        let found = latest(&mut transaction, project_id).await?;
        transaction.commit().await?;
        Ok(found.unwrap_or_else(|| PlacementPolicyResponse {
            project_id,
            version: 0,
            policy: PlacementPolicy::default(),
            defined_by: None,
            defined_at: None,
        }))
    }
}

async fn latest(
    connection: &mut PgConnection,
    project_id: ProjectId,
) -> Result<Option<PlacementPolicyResponse>, StorageError> {
    let row: Option<PolicyRow> = sqlx::query_as(
        "SELECT version, policy, defined_by, defined_at FROM placement_policies
         WHERE project_id = $1 ORDER BY version DESC LIMIT 1",
    )
    .bind(project_id.0)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row.map(|row| row.into_response(project_id)))
}

#[derive(sqlx::FromRow)]
struct PolicyRow {
    version: i32,
    policy: Json<PlacementPolicy>,
    defined_by: Option<Uuid>,
    defined_at: DateTime<Utc>,
}

impl PolicyRow {
    fn into_response(self, project_id: ProjectId) -> PlacementPolicyResponse {
        PlacementPolicyResponse {
            project_id,
            version: self.version,
            policy: self.policy.0,
            defined_by: self.defined_by.map(UserId),
            defined_at: Some(self.defined_at),
        }
    }
}
