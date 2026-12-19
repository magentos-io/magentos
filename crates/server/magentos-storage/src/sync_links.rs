//! Sync links: an environment mirrored to or from an external platform
//! (ADR 0017). The platform's credential lives with its connection; nothing
//! here is secret.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    ConnectionId, CreateSyncLinkRequest, DeleteSyncLinkResponse, EnvironmentName, OrganizationId,
    ProjectId, RepositoryId, SecretScope, SyncDirection, SyncLinkId, SyncLinkResponse, SyncStatus,
    UserId,
};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Executed, request_hash},
    connection_usable_by_project,
    secrets::{lock_scope, scope_column, secret_event},
};

const CREATE_SCOPE: &str = "sync_links.create";
const DELETE_SCOPE: &str = "sync_links.delete";

const LINK_COLUMNS: &str = "id, organization_id, user_id, project_id, repository_id, environment, \
     connection_id, repository, remote_environment, direction, prune, last_run_at, last_status, \
     last_error, created_at";

impl Store {
    /// The links a scope owns, oldest first.
    pub async fn list_sync_links(
        &self,
        scope: SecretScope,
    ) -> Result<Vec<SyncLinkResponse>, StorageError> {
        self.ensure_secret_scope(scope).await?;
        sqlx::query_as::<_, LinkRow>(&format!(
            "SELECT {LINK_COLUMNS} FROM environment_sync_links WHERE {}=$1 ORDER BY created_at, id",
            scope_column(scope)
        ))
        .bind(scope.id())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(SyncLinkResponse::try_from)
        .collect()
    }

    /// One link of a scope.
    pub async fn get_sync_link(
        &self,
        scope: SecretScope,
        link_id: SyncLinkId,
    ) -> Result<SyncLinkResponse, StorageError> {
        sqlx::query_as::<_, LinkRow>(&format!(
            "SELECT {LINK_COLUMNS} FROM environment_sync_links WHERE id=$1 AND {}=$2",
            scope_column(scope)
        ))
        .bind(link_id.0)
        .bind(scope.id())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::SyncLinkNotFound)
        .and_then(SyncLinkResponse::try_from)
    }

    /// Links a scope's environment to a platform's repository. The connection
    /// must be one the scope may use: a project or repository uses what its
    /// project can, an organization or user only its own.
    pub async fn create_sync_link(
        &self,
        scope: SecretScope,
        request: CreateSyncLinkRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SyncLinkResponse, StorageError> {
        let hash = request_hash(CREATE_SCOPE, &(scope, &request))?;
        if !self
            .connection_usable_by_scope(request.connection_id, scope)
            .await?
        {
            return Err(StorageError::ConnectionNotUsable);
        }
        self.run_command(
            CREATE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let id = Uuid::new_v4();
                sqlx::query(&format!(
                    "INSERT INTO environment_sync_links
                         (id, {}, environment, connection_id, repository, remote_environment,
                          direction, prune)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    scope_column(scope)
                ))
                .bind(id)
                .bind(scope.id())
                .bind(request.environment.as_ref().map(EnvironmentName::as_str))
                .bind(request.connection_id.0)
                .bind(&request.repository)
                .bind(request.remote_environment.as_deref())
                .bind(request.direction.as_str())
                .bind(request.prune)
                .execute(&mut **transaction)
                .await?;
                let row = sqlx::query_as::<_, LinkRow>(&format!(
                    "SELECT {LINK_COLUMNS} FROM environment_sync_links WHERE id=$1"
                ))
                .bind(id)
                .fetch_one(&mut **transaction)
                .await?;
                let response = SyncLinkResponse::try_from(row)?;
                let event = secret_event(
                    scope,
                    "io.magentos.environment.sync_link_created.v1",
                    actor,
                    &response,
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Removes a link. What the platform already holds stays.
    pub async fn delete_sync_link(
        &self,
        scope: SecretScope,
        link_id: SyncLinkId,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<DeleteSyncLinkResponse, StorageError> {
        let hash = request_hash(DELETE_SCOPE, &(scope, link_id))?;
        self.run_command(
            DELETE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let deleted = sqlx::query(&format!(
                    "DELETE FROM environment_sync_links WHERE id=$1 AND {}=$2",
                    scope_column(scope)
                ))
                .bind(link_id.0)
                .bind(scope.id())
                .execute(&mut **transaction)
                .await?
                .rows_affected();
                if deleted == 0 {
                    return Err(StorageError::SyncLinkNotFound);
                }
                let response = DeleteSyncLinkResponse { id: link_id };
                let event = secret_event(
                    scope,
                    "io.magentos.environment.sync_link_deleted.v1",
                    actor,
                    &response,
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Records how a run ended.
    pub async fn record_sync_run(
        &self,
        link_id: SyncLinkId,
        status: SyncStatus,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        let mut transaction = self.begin_change("sync_links.record_run").await?;
        sqlx::query(
            "UPDATE environment_sync_links
             SET last_run_at = now(), last_status = $2, last_error = $3 WHERE id = $1",
        )
        .bind(link_id.0)
        .bind(status.as_str())
        .bind(error.map(|text| text.chars().take(2000).collect::<String>()))
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn connection_usable_by_scope(
        &self,
        connection_id: ConnectionId,
        scope: SecretScope,
    ) -> Result<bool, StorageError> {
        match scope {
            SecretScope::Project(project) => {
                connection_usable_by_project(&self.pool, connection_id.0, project.0).await
            }
            SecretScope::Repository(repository) => {
                match crate::repository_project_id(&self.pool, repository.0).await? {
                    Some(project) => {
                        connection_usable_by_project(&self.pool, connection_id.0, project).await
                    }
                    None => Ok(false),
                }
            }
            SecretScope::Organization(organization) => Ok(sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM connections WHERE id = $1 AND organization_id = $2)",
            )
            .bind(connection_id.0)
            .bind(organization.0)
            .fetch_one(&self.pool)
            .await?),
            SecretScope::Owner(user) => Ok(sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM connections WHERE id = $1 AND user_id = $2)",
            )
            .bind(connection_id.0)
            .bind(user.0)
            .fetch_one(&self.pool)
            .await?),
        }
    }
}

#[derive(FromRow)]
struct LinkRow {
    id: Uuid,
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    environment: Option<String>,
    connection_id: Uuid,
    repository: String,
    remote_environment: Option<String>,
    direction: String,
    prune: bool,
    last_run_at: Option<DateTime<Utc>>,
    last_status: Option<String>,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
}

impl TryFrom<LinkRow> for SyncLinkResponse {
    type Error = StorageError;

    fn try_from(row: LinkRow) -> Result<Self, Self::Error> {
        let scope = match (
            row.organization_id,
            row.user_id,
            row.project_id,
            row.repository_id,
        ) {
            (Some(id), None, None, None) => SecretScope::Organization(OrganizationId(id)),
            (None, Some(id), None, None) => SecretScope::Owner(UserId(id)),
            (None, None, Some(id), None) => SecretScope::Project(ProjectId(id)),
            (None, None, None, Some(id)) => SecretScope::Repository(RepositoryId(id)),
            _ => return Err(StorageError::InvalidSecret),
        };
        Ok(Self {
            id: SyncLinkId(row.id),
            scope,
            environment: row
                .environment
                .map(EnvironmentName::new)
                .transpose()
                .map_err(|_| StorageError::InvalidSecret)?,
            connection_id: ConnectionId(row.connection_id),
            repository: row.repository,
            remote_environment: row.remote_environment,
            direction: SyncDirection::parse(&row.direction).ok_or(StorageError::InvalidSecret)?,
            prune: row.prune,
            last_run_at: row.last_run_at,
            last_status: row
                .last_status
                .as_deref()
                .map(|status| SyncStatus::parse(status).ok_or(StorageError::InvalidSecret))
                .transpose()?,
            last_error: row.last_error,
            created_at: row.created_at,
        })
    }
}
