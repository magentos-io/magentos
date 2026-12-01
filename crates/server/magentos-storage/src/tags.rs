//! Key/value tags on projects, repositories, tasks, and agents.

use chrono::{DateTime, Utc};
use magentos_contracts::{TagKey, TagResponse, TagTarget, UserId};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    not_found,
};

const TAG_SET_SCOPE: &str = "tags.set";
const TAG_REMOVE_SCOPE: &str = "tags.remove";

impl Store {
    /// Sets a tag on a resource, replacing the value of an existing key.
    pub async fn set_tag(
        &self,
        target: TagTarget,
        key: TagKey,
        value: String,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TagResponse, StorageError> {
        if matches!(target, TagTarget::Task(_)) {
            magentos_contracts::validate_requirement_tag(key.as_str(), &value)
                .map_err(StorageError::InvalidRequest)?;
        }
        let hash = request_hash(TAG_SET_SCOPE, &(target, &key, &value))?;
        self.run_command(
            TAG_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_target(transaction, target).await?;
                let column = target_column(target);
                let row = sqlx::query_as::<_, TagRow>(&format!(
                    "INSERT INTO resource_tags (id, {column}, key, value)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT ({column}, key) WHERE {column} IS NOT NULL
                     DO UPDATE SET value = EXCLUDED.value
                     RETURNING key, value, created_at"
                ))
                .bind(Uuid::new_v4())
                .bind(target.id())
                .bind(key.as_str())
                .bind(&value)
                .fetch_one(&mut **transaction)
                .await?;
                let response = TagResponse::try_from(row)?;
                let event = tag_event(target, "io.magentos.tag.set.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Removes a tag from a resource and returns the removed tag.
    pub async fn remove_tag(
        &self,
        target: TagTarget,
        key: TagKey,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TagResponse, StorageError> {
        let hash = request_hash(TAG_REMOVE_SCOPE, &(target, &key))?;
        self.run_command(
            TAG_REMOVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_target(transaction, target).await?;
                let column = target_column(target);
                let row = sqlx::query_as::<_, TagRow>(&format!(
                    "DELETE FROM resource_tags WHERE {column}=$1 AND key=$2
                     RETURNING key, value, created_at"
                ))
                .bind(target.id())
                .bind(key.as_str())
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::TagNotFound)?;
                let response = TagResponse::try_from(row)?;
                let event = tag_event(target, "io.magentos.tag.removed.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Lists the tags on a resource, ordered by key.
    pub async fn list_tags(&self, target: TagTarget) -> Result<Vec<TagResponse>, StorageError> {
        let exists = sqlx::query_scalar::<_, bool>(&format!(
            "SELECT EXISTS(SELECT 1 FROM {} WHERE id=$1)",
            target.resource().path()
        ))
        .bind(target.id())
        .fetch_one(&self.pool)
        .await?;
        if !exists {
            return Err(not_found(target.resource()));
        }
        let column = target_column(target);
        sqlx::query_as::<_, TagRow>(&format!(
            "SELECT key, value, created_at FROM resource_tags WHERE {column}=$1 ORDER BY key"
        ))
        .bind(target.id())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(TagResponse::try_from)
        .collect()
    }
}

fn target_column(target: TagTarget) -> &'static str {
    match target {
        TagTarget::Project(_) => "project_id",
        TagTarget::Repository(_) => "repository_id",
        TagTarget::Task(_) => "task_id",
        TagTarget::Agent(_) => "agent_id",
    }
}

fn tag_event(
    target: TagTarget,
    event_type: &'static str,
    actor: Option<UserId>,
    tag: &TagResponse,
) -> Result<NewEvent, StorageError> {
    NewEvent::new(
        target.resource().aggregate_type(),
        target.id(),
        event_type,
        &Audited::new(actor, tag),
    )
}

async fn lock_target(
    transaction: &mut Transaction<'_, Postgres>,
    target: TagTarget,
) -> Result<(), StorageError> {
    let exists = sqlx::query_scalar::<_, bool>(&format!(
        "SELECT EXISTS(SELECT 1 FROM {} WHERE id=$1 FOR KEY SHARE)",
        target.resource().path()
    ))
    .bind(target.id())
    .fetch_one(&mut **transaction)
    .await?;
    if exists {
        Ok(())
    } else {
        Err(not_found(target.resource()))
    }
}

#[derive(FromRow)]
struct TagRow {
    key: String,
    value: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<TagRow> for TagResponse {
    type Error = StorageError;

    fn try_from(row: TagRow) -> Result<Self, Self::Error> {
        Ok(Self {
            key: TagKey::new(row.key).map_err(|_| StorageError::InvalidTag)?,
            value: row.value,
            created_at: row.created_at,
        })
    }
}
