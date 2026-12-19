//! Scoped secrets: which secrets an organisation, a user, a project, or a
//! repository holds, in which environment, and who read them. The values live in the vault; this module never sees
//! one.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentPrincipal, DeleteSecretResponse, EnvironmentName, OrganizationId, ProjectId, RepositoryId,
    SecretExposure, SecretName, SecretResponse, SecretScope, TaskId, UserId,
};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    not_found,
};

const SECRET_SET_SCOPE: &str = "secrets.set";
const SECRET_DELETE_SCOPE: &str = "secrets.delete";
const SECRET_READ_OPERATION: &str = "secrets.read";

/// A secret a task receives, without its value: the caller reads the value
/// from the vault.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSecretRef {
    /// The environment variable it becomes.
    pub name: SecretName,
    /// How far it may reach on the runner.
    pub exposure: SecretExposure,
    /// Its owner: the task's repository, its project, or the project's owner.
    pub scope: SecretScope,
    /// The environment it belongs to; `None` for a base layer.
    pub environment: Option<EnvironmentName>,
}

impl Store {
    /// Fails with the scope's not-found error unless it exists, so that the
    /// caller writes nothing to the vault for an owner that is not there.
    pub async fn ensure_secret_scope(&self, scope: SecretScope) -> Result<(), StorageError> {
        let exists = sqlx::query_scalar::<_, bool>(&format!(
            "SELECT EXISTS(SELECT 1 FROM {} WHERE id=$1)",
            scope.resource().path()
        ))
        .bind(scope.id())
        .fetch_one(&self.pool)
        .await?;
        if exists {
            Ok(())
        } else {
            Err(not_found(scope.resource()))
        }
    }

    /// Lists the secrets of a scope by name, without values.
    pub async fn list_secrets(
        &self,
        scope: SecretScope,
    ) -> Result<Vec<SecretResponse>, StorageError> {
        self.ensure_secret_scope(scope).await?;
        sqlx::query_as::<_, SecretRow>(&format!(
            "SELECT {SECRET_COLUMNS} FROM secrets WHERE {}=$1
             ORDER BY environment NULLS FIRST, name",
            scope_column(scope)
        ))
        .bind(scope.id())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(SecretResponse::try_from)
        .collect()
    }

    /// The response of a [`Self::set_secret`] that already ran under this key,
    /// so the caller can skip writing the vault again.
    pub async fn stored_secret_set(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        exposure: SecretExposure,
        idempotency_key: &str,
    ) -> Result<Option<SecretResponse>, StorageError> {
        let hash = request_hash(SECRET_SET_SCOPE, &(scope, environment, name, exposure))?;
        self.stored_response(SECRET_SET_SCOPE, idempotency_key, &hash)
            .await
    }

    /// Records that a secret holds the vault's `version` of its value.
    ///
    /// The caller writes the value to the vault first. The value is not part
    /// of the idempotency comparison, so that no digest of it is stored: a
    /// retry must reuse a key only for the same value.
    pub async fn set_secret(
        &self,
        key: SecretKey,
        exposure: SecretExposure,
        version: i64,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<SecretResponse, StorageError> {
        let SecretKey {
            scope,
            environment,
            name,
        } = key;
        let hash = request_hash(SECRET_SET_SCOPE, &(scope, &environment, &name, exposure))?;
        self.run_command(
            SECRET_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let column = scope_column(scope);
                let row = sqlx::query_as::<_, SecretRow>(&format!(
                    "INSERT INTO secrets (id, {column}, environment, name, exposure, version)
                     VALUES ($1, $2, $6, $3, $4, $5)
                     ON CONFLICT ({column}, COALESCE(environment, ''), name)
                     WHERE {column} IS NOT NULL
                     DO UPDATE SET exposure = EXCLUDED.exposure,
                                   version = EXCLUDED.version,
                                   updated_at = now()
                     RETURNING {SECRET_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(scope.id())
                .bind(name.as_str())
                .bind(exposure.as_str())
                .bind(version)
                .bind(environment.as_ref().map(EnvironmentName::as_str))
                .fetch_one(&mut **transaction)
                .await?;
                touch_environment(transaction, scope, environment.as_ref()).await?;
                let response = SecretResponse::try_from(row)?;
                let event = secret_event(scope, "io.magentos.secret.set.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The response of a [`Self::delete_secret`] that already ran under this
    /// key, so the caller can skip deleting from the vault again.
    pub async fn stored_secret_delete(
        &self,
        scope: SecretScope,
        environment: Option<&EnvironmentName>,
        name: &SecretName,
        idempotency_key: &str,
    ) -> Result<Option<DeleteSecretResponse>, StorageError> {
        let hash = request_hash(SECRET_DELETE_SCOPE, &(scope, environment, name))?;
        self.stored_response(SECRET_DELETE_SCOPE, idempotency_key, &hash)
            .await
    }

    /// Forgets a secret. The caller deletes its value from the vault first.
    pub async fn delete_secret(
        &self,
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<DeleteSecretResponse, StorageError> {
        let hash = request_hash(SECRET_DELETE_SCOPE, &(scope, &environment, &name))?;
        self.run_command(
            SECRET_DELETE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let deleted = sqlx::query(&format!(
                    "DELETE FROM secrets
                     WHERE {}=$1 AND name=$2 AND environment IS NOT DISTINCT FROM $3",
                    scope_column(scope)
                ))
                .bind(scope.id())
                .bind(name.as_str())
                .bind(environment.as_ref().map(EnvironmentName::as_str))
                .execute(&mut **transaction)
                .await?
                .rows_affected();
                if deleted == 0 {
                    return Err(StorageError::SecretNotFound);
                }
                touch_environment(transaction, scope, environment.as_ref()).await?;
                let response = DeleteSecretResponse {
                    name,
                    scope,
                    environment,
                };
                let event = secret_event(scope, "io.magentos.secret.deleted.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The secrets the agent holding the task's lease at `lease_epoch`
    /// receives: see [`Self::task_environment`]. By name.
    pub async fn task_secrets(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        lease_epoch: i64,
    ) -> Result<Vec<TaskSecretRef>, StorageError> {
        let delivered = self.task_environment(task_id, agent, lease_epoch).await?;
        // The older route cannot prove a trusted host: secrets of an
        // environment that asks for one go only through the parcel.
        if delivered.secrets_need_trusted_host && !delivered.secrets.is_empty() {
            return Err(StorageError::AccessForbidden(
                "this environment sends its secrets only through the task's parcel".to_owned(),
            ));
        }
        Ok(delivered.secrets)
    }

    /// Records that the agent read the values of these secrets of the task,
    /// so the change log shows who read what. Names only.
    pub async fn record_secret_read(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        lease_epoch: i64,
        environment: Option<&EnvironmentName>,
        names: &[SecretName],
    ) -> Result<(), StorageError> {
        let mut transaction = self.begin_change(SECRET_READ_OPERATION).await?;
        sqlx::query(
            "INSERT INTO secret_reads (id, task_id, agent_id, lease_epoch, names, environment)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::new_v4())
        .bind(task_id.0)
        .bind(agent.agent_id.0)
        .bind(lease_epoch)
        .bind(names.iter().map(SecretName::as_str).collect::<Vec<_>>())
        .bind(environment.map(EnvironmentName::as_str))
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Every secret deleting `scope` with `force` would remove: its own, and
    /// for an organisation or a user, those of its projects.
    pub async fn secrets_under(&self, scope: SecretScope) -> Result<Vec<SecretKey>, StorageError> {
        let filter = match scope {
            SecretScope::Organization(_) => {
                "organization_id = $1
                 OR project_id IN (SELECT id FROM projects WHERE organization_id = $1)
                 OR repository_id IN (SELECT repository.id FROM repositories repository
                    JOIN projects project ON project.id = repository.project_id
                    WHERE project.organization_id = $1)"
            }
            SecretScope::Owner(_) => {
                "user_id = $1
                 OR project_id IN (SELECT id FROM projects WHERE user_id = $1)
                 OR repository_id IN (SELECT repository.id FROM repositories repository
                    JOIN projects project ON project.id = repository.project_id
                    WHERE project.user_id = $1)"
            }
            SecretScope::Project(_) => {
                "project_id = $1
                 OR repository_id IN (SELECT id FROM repositories WHERE project_id = $1)"
            }
            SecretScope::Repository(_) => "repository_id = $1",
        };
        sqlx::query_as::<_, SecretRow>(&format!(
            "SELECT {SECRET_COLUMNS} FROM secrets WHERE {filter} ORDER BY name"
        ))
        .bind(scope.id())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|row| {
            SecretResponse::try_from(row).map(|secret| SecretKey {
                scope: secret.scope,
                environment: secret.environment,
                name: secret.name,
            })
        })
        .collect()
    }
}

/// Where one secret's value is kept in the vault.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SecretKey {
    /// Its owner.
    pub scope: SecretScope,
    /// The environment it belongs to, if any.
    pub environment: Option<EnvironmentName>,
    /// Its name.
    pub name: SecretName,
}

pub(crate) const SECRET_COLUMNS: &str = "organization_id, user_id, project_id, repository_id, environment, \
     name, exposure, version, created_at, updated_at";

#[derive(FromRow)]
pub(crate) struct SecretRow {
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    environment: Option<String>,
    name: String,
    exposure: String,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<SecretRow> for SecretResponse {
    type Error = StorageError;

    fn try_from(row: SecretRow) -> Result<Self, Self::Error> {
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
            name: SecretName::new(row.name).map_err(|_| StorageError::InvalidSecret)?,
            environment: row
                .environment
                .map(EnvironmentName::new)
                .transpose()
                .map_err(|_| StorageError::InvalidSecret)?,
            scope,
            exposure: SecretExposure::parse(&row.exposure).ok_or(StorageError::InvalidSecret)?,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

pub(crate) fn scope_column(scope: SecretScope) -> &'static str {
    match scope {
        SecretScope::Organization(_) => "organization_id",
        SecretScope::Owner(_) => "user_id",
        SecretScope::Project(_) => "project_id",
        SecretScope::Repository(_) => "repository_id",
    }
}

/// Raises an environment's revision because its contents changed, creating
/// its record, with no access for agents, the first time something is put in
/// it. The base layer has no record.
pub(crate) async fn touch_environment(
    transaction: &mut Transaction<'_, Postgres>,
    scope: SecretScope,
    environment: Option<&EnvironmentName>,
) -> Result<(), StorageError> {
    let Some(environment) = environment else {
        return Ok(());
    };
    let column = scope_column(scope);
    sqlx::query(&format!(
        "INSERT INTO environments (id, {column}, name) VALUES ($1, $2, $3)
         ON CONFLICT ({column}, name) WHERE {column} IS NOT NULL
         DO UPDATE SET revision = environments.revision + 1, updated_at = now()"
    ))
    .bind(Uuid::new_v4())
    .bind(scope.id())
    .bind(environment.as_str())
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Locks the owner, so that a secret is never set on a scope being deleted.
pub(crate) async fn lock_scope(
    transaction: &mut Transaction<'_, Postgres>,
    scope: SecretScope,
) -> Result<(), StorageError> {
    let exists = sqlx::query_scalar::<_, bool>(&format!(
        "SELECT EXISTS(SELECT 1 FROM {} WHERE id=$1 FOR UPDATE)",
        scope.resource().path()
    ))
    .bind(scope.id())
    .fetch_one(&mut **transaction)
    .await?;
    if exists {
        Ok(())
    } else {
        Err(not_found(scope.resource()))
    }
}

pub(crate) fn secret_event(
    scope: SecretScope,
    event_type: &'static str,
    actor: Option<UserId>,
    record: &impl serde::Serialize,
) -> Result<NewEvent, StorageError> {
    NewEvent::new(
        scope.resource().aggregate_type(),
        scope.id(),
        event_type,
        &Audited::new(actor, record),
    )
}
