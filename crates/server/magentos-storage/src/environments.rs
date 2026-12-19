//! Environments and variables: what each scope defines, and what a task
//! receives from them (ADR 0017). The values of secrets live in the vault;
//! this module never sees one. A variable's value is not secret and is kept
//! here.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentPrincipal, DeleteEnvironmentResponse, DeleteVariableResponse, EnvironmentName,
    EnvironmentResponse, EnvironmentRevisionResponse, EnvironmentRevisionSummary,
    EnvironmentSnapshot, OrganizationId, ProjectId, PutEnvironmentRequest, RepositoryId,
    SecretAccess, SecretExposure, SecretName, SecretResponse, SecretScope, SetVariableRequest,
    TaskId, TaskVariable, UserId, VariableAccess, VariableResponse,
};
use magentos_domain::environment::{Entry, Level, agent_environment, resolve};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    LeaseRow, StorageError, Store, TASK_LEASE_RESOURCE_TYPE, TaskSecretRef,
    command::{Executed, request_hash},
    ensure_task_in_project,
    secrets::{
        SECRET_COLUMNS, SecretKey, SecretRow, lock_scope, scope_column, secret_event,
        touch_environment,
    },
    verify_lease_holder,
};

const ENVIRONMENT_PUT_SCOPE: &str = "environments.put";
const ENVIRONMENT_DELETE_SCOPE: &str = "environments.delete";
const VARIABLE_SET_SCOPE: &str = "variables.set";
const VARIABLE_DELETE_SCOPE: &str = "variables.delete";
const ENVIRONMENT_ROLLBACK_SCOPE: &str = "environments.rollback";

/// What the agent holding a task's lease receives from the task's scopes.
#[derive(Clone, Debug, Default)]
pub struct TaskEnvironment {
    /// The environment the task runs with, if it has one that exists.
    pub selected: Option<EnvironmentName>,
    /// The variables, by name, the narrowest scope winning.
    pub variables: Vec<TaskVariable>,
    /// The secrets, by name, without their values.
    pub secrets: Vec<TaskSecretRef>,
    /// Whether the selected environment sends its secrets only to a runner
    /// host an operator trusts (ADR 0019). Base-layer secrets do not ask.
    pub secrets_need_trusted_host: bool,
}

impl Store {
    /// Lists the environments a scope defines, by name.
    pub async fn list_environments(
        &self,
        scope: SecretScope,
    ) -> Result<Vec<EnvironmentResponse>, StorageError> {
        self.ensure_secret_scope(scope).await?;
        sqlx::query_as::<_, EnvironmentRow>(&format!(
            "SELECT {ENVIRONMENT_COLUMNS} FROM environments WHERE {}=$1 ORDER BY name",
            scope_column(scope)
        ))
        .bind(scope.id())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(EnvironmentResponse::try_from)
        .collect()
    }

    /// Creates an environment, or changes the settings the request names.
    pub async fn put_environment(
        &self,
        scope: SecretScope,
        name: EnvironmentName,
        request: PutEnvironmentRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<EnvironmentResponse, StorageError> {
        let hash = request_hash(ENVIRONMENT_PUT_SCOPE, &(scope, &name, &request))?;
        self.run_command(
            ENVIRONMENT_PUT_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let column = scope_column(scope);
                let row = sqlx::query_as::<_, EnvironmentRow>(&format!(
                    "INSERT INTO environments
                         (id, {column}, name, description, agent_variables, agent_secrets,
                          require_trusted_host)
                     VALUES ($1, $2, $3, COALESCE($4, ''), COALESCE($5, 'none'),
                             COALESCE($6, 'none'), COALESCE($7, TRUE))
                     ON CONFLICT ({column}, name) WHERE {column} IS NOT NULL
                     DO UPDATE SET
                         description = COALESCE($4, environments.description),
                         agent_variables = COALESCE($5, environments.agent_variables),
                         agent_secrets = COALESCE($6, environments.agent_secrets),
                         require_trusted_host =
                             COALESCE($7, environments.require_trusted_host),
                         revision = environments.revision + 1,
                         updated_at = now()
                     RETURNING {ENVIRONMENT_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(scope.id())
                .bind(name.as_str())
                .bind(request.description.as_deref())
                .bind(request.agent_variables.map(VariableAccess::as_str))
                .bind(request.agent_secrets.map(SecretAccess::as_str))
                .bind(request.require_trusted_host)
                .fetch_one(&mut **transaction)
                .await?;
                let response = EnvironmentResponse::try_from(row)?;
                let event =
                    secret_event(scope, "io.magentos.environment.put.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// The secrets an environment of a scope holds, so that the caller can
    /// delete their values from the vault before the environment goes.
    pub async fn environment_secrets(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
    ) -> Result<Vec<SecretKey>, StorageError> {
        sqlx::query_as::<_, SecretRow>(&format!(
            "SELECT {SECRET_COLUMNS} FROM secrets WHERE {}=$1 AND environment=$2 ORDER BY name",
            scope_column(scope)
        ))
        .bind(scope.id())
        .bind(name.as_str())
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

    /// Deletes an environment of a scope with its variables and the records of
    /// its secrets. The caller deletes the values from the vault first.
    pub async fn delete_environment(
        &self,
        scope: SecretScope,
        name: EnvironmentName,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<DeleteEnvironmentResponse, StorageError> {
        let hash = request_hash(ENVIRONMENT_DELETE_SCOPE, &(scope, &name))?;
        self.run_command(
            ENVIRONMENT_DELETE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let column = scope_column(scope);
                for table in ["secrets", "variables"] {
                    sqlx::query(&format!(
                        "DELETE FROM {table} WHERE {column}=$1 AND environment=$2"
                    ))
                    .bind(scope.id())
                    .bind(name.as_str())
                    .execute(&mut **transaction)
                    .await?;
                }
                let deleted = sqlx::query(&format!(
                    "DELETE FROM environments WHERE {column}=$1 AND name=$2"
                ))
                .bind(scope.id())
                .bind(name.as_str())
                .execute(&mut **transaction)
                .await?
                .rows_affected();
                if deleted == 0 {
                    return Err(StorageError::EnvironmentNotFound);
                }
                let response = DeleteEnvironmentResponse { name, scope };
                let event = secret_event(
                    scope,
                    "io.magentos.environment.deleted.v1",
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

    /// The revisions of an environment, newest first.
    pub async fn list_environment_revisions(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
    ) -> Result<Vec<EnvironmentRevisionSummary>, StorageError> {
        let rows = sqlx::query_as::<_, (i64, DateTime<Utc>, i32, i32)>(&format!(
            "SELECT r.revision, r.created_at,
                    jsonb_array_length(r.snapshot->'variables'),
                    jsonb_array_length(r.snapshot->'secrets')
             FROM environment_revisions r JOIN environments e ON e.id = r.environment_id
             WHERE e.{}=$1 AND e.name=$2 ORDER BY r.revision DESC",
            scope_column(scope)
        ))
        .bind(scope.id())
        .bind(name.as_str())
        .fetch_all(&self.pool)
        .await?;
        if rows.is_empty() {
            return Err(StorageError::EnvironmentNotFound);
        }
        Ok(rows
            .into_iter()
            .map(
                |(revision, created_at, variables, secrets)| EnvironmentRevisionSummary {
                    revision,
                    variables: u32::try_from(variables).unwrap_or_default(),
                    secrets: u32::try_from(secrets).unwrap_or_default(),
                    created_at,
                },
            )
            .collect())
    }

    /// What an environment held at one revision.
    pub async fn get_environment_revision(
        &self,
        scope: SecretScope,
        name: &EnvironmentName,
        revision: i64,
    ) -> Result<EnvironmentRevisionResponse, StorageError> {
        let row: Option<(DateTime<Utc>, sqlx::types::Json<EnvironmentSnapshot>)> =
            sqlx::query_as(&format!(
                "SELECT r.created_at, r.snapshot
                 FROM environment_revisions r JOIN environments e ON e.id = r.environment_id
                 WHERE e.{}=$1 AND e.name=$2 AND r.revision=$3",
                scope_column(scope)
            ))
            .bind(scope.id())
            .bind(name.as_str())
            .bind(revision)
            .fetch_optional(&self.pool)
            .await?;
        let (created_at, snapshot) = row.ok_or(StorageError::EnvironmentRevisionNotFound)?;
        Ok(EnvironmentRevisionResponse {
            revision,
            created_at,
            snapshot: snapshot.0,
        })
    }

    /// Returns an environment's settings and variables to a revision, as a new
    /// revision. Its secrets are left as they are.
    pub async fn rollback_environment(
        &self,
        scope: SecretScope,
        name: EnvironmentName,
        revision: i64,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<EnvironmentResponse, StorageError> {
        let hash = request_hash(ENVIRONMENT_ROLLBACK_SCOPE, &(scope, &name, revision))?;
        self.run_command(
            ENVIRONMENT_ROLLBACK_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let column = scope_column(scope);
                let found: Option<(Uuid, Option<sqlx::types::Json<EnvironmentSnapshot>>)> =
                    sqlx::query_as(&format!(
                        "SELECT e.id, r.snapshot
                         FROM environments e
                         LEFT JOIN environment_revisions r
                           ON r.environment_id = e.id AND r.revision = $3
                         WHERE e.{column}=$1 AND e.name=$2 FOR UPDATE OF e"
                    ))
                    .bind(scope.id())
                    .bind(name.as_str())
                    .bind(revision)
                    .fetch_optional(&mut **transaction)
                    .await?;
                let (_, snapshot) = found.ok_or(StorageError::EnvironmentNotFound)?;
                let snapshot = snapshot.ok_or(StorageError::EnvironmentRevisionNotFound)?.0;

                let names: Vec<&str> = snapshot
                    .variables
                    .iter()
                    .map(|variable| variable.name.as_str())
                    .collect();
                sqlx::query(&format!(
                    "DELETE FROM variables
                     WHERE {column}=$1 AND environment=$2 AND NOT (name = ANY($3))"
                ))
                .bind(scope.id())
                .bind(name.as_str())
                .bind(&names)
                .execute(&mut **transaction)
                .await?;
                for variable in &snapshot.variables {
                    sqlx::query(&format!(
                        "INSERT INTO variables (id, {column}, environment, name, value, exposure)
                         VALUES ($1, $2, $3, $4, $5, $6)
                         ON CONFLICT ({column}, COALESCE(environment, ''), name)
                         WHERE {column} IS NOT NULL
                         DO UPDATE SET value = EXCLUDED.value, exposure = EXCLUDED.exposure,
                                       version = variables.version + 1, updated_at = now()
                         WHERE variables.value IS DISTINCT FROM EXCLUDED.value
                            OR variables.exposure IS DISTINCT FROM EXCLUDED.exposure"
                    ))
                    .bind(Uuid::new_v4())
                    .bind(scope.id())
                    .bind(name.as_str())
                    .bind(variable.name.as_str())
                    .bind(&variable.value)
                    .bind(variable.exposure.as_str())
                    .execute(&mut **transaction)
                    .await?;
                }
                // One update raises the revision once, whatever changed above.
                let row = sqlx::query_as::<_, EnvironmentRow>(&format!(
                    "UPDATE environments
                     SET description = $3, agent_variables = $4, agent_secrets = $5,
                         require_trusted_host = $6, revision = revision + 1, updated_at = now()
                     WHERE {column}=$1 AND name=$2
                     RETURNING {ENVIRONMENT_COLUMNS}"
                ))
                .bind(scope.id())
                .bind(name.as_str())
                .bind(&snapshot.settings.description)
                .bind(snapshot.settings.agent_variables.as_str())
                .bind(snapshot.settings.agent_secrets.as_str())
                .bind(snapshot.settings.require_trusted_host)
                .fetch_one(&mut **transaction)
                .await?;
                let response = EnvironmentResponse::try_from(row)?;
                let event = secret_event(
                    scope,
                    "io.magentos.environment.rolled_back.v1",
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

    /// Lists the variables a scope defines: its base layer first, then each
    /// environment, by name.
    pub async fn list_variables(
        &self,
        scope: SecretScope,
    ) -> Result<Vec<VariableResponse>, StorageError> {
        self.ensure_secret_scope(scope).await?;
        sqlx::query_as::<_, VariableRow>(&format!(
            "SELECT {VARIABLE_COLUMNS} FROM variables WHERE {}=$1
             ORDER BY environment NULLS FIRST, name",
            scope_column(scope)
        ))
        .bind(scope.id())
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(VariableResponse::try_from)
        .collect()
    }

    /// Sets a variable, one version more when it exists.
    pub async fn set_variable(
        &self,
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
        request: SetVariableRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<VariableResponse, StorageError> {
        let hash = request_hash(VARIABLE_SET_SCOPE, &(scope, &environment, &name, &request))?;
        self.run_command(
            VARIABLE_SET_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let column = scope_column(scope);
                let row = sqlx::query_as::<_, VariableRow>(&format!(
                    "INSERT INTO variables (id, {column}, environment, name, value, exposure)
                     VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT ({column}, COALESCE(environment, ''), name)
                     WHERE {column} IS NOT NULL
                     DO UPDATE SET value = EXCLUDED.value,
                                   exposure = EXCLUDED.exposure,
                                   version = variables.version + 1,
                                   updated_at = now()
                     RETURNING {VARIABLE_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(scope.id())
                .bind(environment.as_ref().map(EnvironmentName::as_str))
                .bind(name.as_str())
                .bind(&request.value)
                .bind(request.exposure.as_str())
                .fetch_one(&mut **transaction)
                .await?;
                touch_environment(transaction, scope, environment.as_ref()).await?;
                let response = VariableResponse::try_from(row)?;
                let event = secret_event(scope, "io.magentos.variable.set.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Forgets a variable.
    pub async fn delete_variable(
        &self,
        scope: SecretScope,
        environment: Option<EnvironmentName>,
        name: SecretName,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<DeleteVariableResponse, StorageError> {
        let hash = request_hash(VARIABLE_DELETE_SCOPE, &(scope, &environment, &name))?;
        self.run_command(
            VARIABLE_DELETE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                lock_scope(transaction, scope).await?;
                let deleted = sqlx::query(&format!(
                    "DELETE FROM variables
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
                    return Err(StorageError::VariableNotFound);
                }
                touch_environment(transaction, scope, environment.as_ref()).await?;
                let response = DeleteVariableResponse {
                    name,
                    scope,
                    environment,
                };
                let event =
                    secret_event(scope, "io.magentos.variable.deleted.v1", actor, &response)?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// What the agent holding the task's lease at `lease_epoch` receives from
    /// the task's repository, project, and project owner (ADR 0017).
    ///
    /// The base layers always apply. The task's environment (its own, else its
    /// repository's) applies only as far as the narrowest scope that defines
    /// it lets agents read: its variables when `agent_variables` delivers, its
    /// secrets when `agent_secrets` does.
    pub async fn task_environment(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        lease_epoch: i64,
    ) -> Result<TaskEnvironment, StorageError> {
        let mut transaction = self.begin_read().await?;
        ensure_task_in_project(&mut transaction, task_id, agent.project_id).await?;
        let lease = sqlx::query_as::<_, LeaseRow>(
            "SELECT holder_id, epoch, expires_at, holder_harness, holder_model FROM leases
             WHERE resource_type = $1 AND resource_id = $2",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(task_id.0)
        .fetch_optional(&mut *transaction)
        .await?;
        let lease = verify_lease_holder(lease, agent.agent_id.0, lease_epoch)?;
        if lease.expires_at <= Utc::now() {
            return Err(StorageError::LeaseExpired);
        }
        let (organization_id, user_id): (Option<Uuid>, Option<Uuid>) =
            sqlx::query_as("SELECT organization_id, user_id FROM projects WHERE id = $1")
                .bind(agent.project_id.0)
                .fetch_optional(&mut *transaction)
                .await?
                .ok_or(StorageError::ProjectNotFound)?;
        let (repository_id, task_environment, repository_environment): (
            Uuid,
            Option<String>,
            Option<String>,
        ) = sqlx::query_as(
            "SELECT task.repository_id, task.environment, repository.agent_environment
             FROM tasks task JOIN repositories repository ON repository.id = task.repository_id
             WHERE task.id = $1",
        )
        .bind(task_id.0)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(StorageError::TaskNotFound)?;

        let selected = agent_environment(
            task_environment.as_deref(),
            repository_environment.as_deref(),
        );
        let mut variables_from: Option<&str> = None;
        let mut secrets_from: Option<&str> = None;
        let mut selected_name = None;
        let mut secrets_need_trusted_host = false;
        if let Some(name) = selected {
            let access: Option<(String, String, bool)> = sqlx::query_as(
                "SELECT agent_variables, agent_secrets, require_trusted_host FROM environments
                 WHERE name = $1
                   AND (repository_id = $2 OR project_id = $3
                        OR organization_id = $4 OR user_id = $5)
                 ORDER BY (repository_id IS NULL), (project_id IS NULL)
                 LIMIT 1",
            )
            .bind(name)
            .bind(repository_id)
            .bind(agent.project_id.0)
            .bind(organization_id)
            .bind(user_id)
            .fetch_optional(&mut *transaction)
            .await?;
            if let Some((variables, secrets, require_trusted)) = access {
                selected_name = EnvironmentName::new(name).ok();
                if VariableAccess::parse(&variables).is_some_and(VariableAccess::delivers) {
                    variables_from = Some(name);
                }
                if SecretAccess::parse(&secrets).is_some_and(SecretAccess::delivers) {
                    secrets_from = Some(name);
                    secrets_need_trusted_host = require_trusted;
                }
            }
        }

        let variable_rows = sqlx::query_as::<_, VariableRow>(&format!(
            "SELECT {VARIABLE_COLUMNS} FROM variables
             WHERE (repository_id = $1 OR project_id = $2 OR organization_id = $3 OR user_id = $4)
               AND (environment IS NULL OR environment = $5)"
        ))
        .bind(repository_id)
        .bind(agent.project_id.0)
        .bind(organization_id)
        .bind(user_id)
        .bind(variables_from)
        .fetch_all(&mut *transaction)
        .await?;
        let secret_rows = sqlx::query_as::<_, SecretRow>(&format!(
            "SELECT {SECRET_COLUMNS} FROM secrets
             WHERE (repository_id = $1 OR project_id = $2 OR organization_id = $3 OR user_id = $4)
               AND (environment IS NULL OR environment = $5)"
        ))
        .bind(repository_id)
        .bind(agent.project_id.0)
        .bind(organization_id)
        .bind(user_id)
        .bind(secrets_from)
        .fetch_all(&mut *transaction)
        .await?;
        transaction.commit().await?;

        let mut variable_entries = Vec::with_capacity(variable_rows.len());
        for row in variable_rows {
            let variable = VariableResponse::try_from(row)?;
            variable_entries.push(Entry {
                level: level_of(variable.scope),
                environment: variable.environment.as_ref().map(ToString::to_string),
                name: variable.name.to_string(),
                value: TaskVariable {
                    name: variable.name,
                    value: variable.value,
                    exposure: variable.exposure,
                    scope: variable.scope,
                    environment: variable.environment,
                },
            });
        }
        let mut secret_entries = Vec::with_capacity(secret_rows.len());
        for row in secret_rows {
            let secret = SecretResponse::try_from(row)?;
            secret_entries.push(Entry {
                level: level_of(secret.scope),
                environment: secret.environment.as_ref().map(ToString::to_string),
                name: secret.name.to_string(),
                value: TaskSecretRef {
                    name: secret.name,
                    exposure: secret.exposure,
                    scope: secret.scope,
                    environment: secret.environment,
                },
            });
        }
        Ok(TaskEnvironment {
            selected: selected_name,
            secrets_need_trusted_host,
            variables: resolve(&variable_entries, variables_from)
                .into_iter()
                .map(|resolved| resolved.entry.value)
                .collect(),
            secrets: resolve(&secret_entries, secrets_from)
                .into_iter()
                .map(|resolved| resolved.entry.value)
                .collect(),
        })
    }
}

fn level_of(scope: SecretScope) -> Level {
    match scope {
        SecretScope::Organization(_) | SecretScope::Owner(_) => Level::Owner,
        SecretScope::Project(_) => Level::Project,
        SecretScope::Repository(_) => Level::Repository,
    }
}

const ENVIRONMENT_COLUMNS: &str = "organization_id, user_id, project_id, repository_id, name, \
     description, agent_variables, agent_secrets, require_trusted_host, revision, \
     created_at, updated_at";

#[derive(FromRow)]
struct EnvironmentRow {
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    name: String,
    description: String,
    agent_variables: String,
    agent_secrets: String,
    require_trusted_host: bool,
    revision: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<EnvironmentRow> for EnvironmentResponse {
    type Error = StorageError;

    fn try_from(row: EnvironmentRow) -> Result<Self, Self::Error> {
        Ok(Self {
            name: EnvironmentName::new(row.name).map_err(|_| StorageError::InvalidSecret)?,
            scope: scope_of(
                row.organization_id,
                row.user_id,
                row.project_id,
                row.repository_id,
            )?,
            description: row.description,
            agent_variables: VariableAccess::parse(&row.agent_variables)
                .ok_or(StorageError::InvalidSecret)?,
            agent_secrets: SecretAccess::parse(&row.agent_secrets)
                .ok_or(StorageError::InvalidSecret)?,
            require_trusted_host: row.require_trusted_host,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

const VARIABLE_COLUMNS: &str = "organization_id, user_id, project_id, repository_id, environment, \
     name, value, exposure, version, created_at, updated_at";

#[derive(FromRow)]
struct VariableRow {
    organization_id: Option<Uuid>,
    user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    environment: Option<String>,
    name: String,
    value: String,
    exposure: String,
    version: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<VariableRow> for VariableResponse {
    type Error = StorageError;

    fn try_from(row: VariableRow) -> Result<Self, Self::Error> {
        Ok(Self {
            name: SecretName::new(row.name).map_err(|_| StorageError::InvalidSecret)?,
            scope: scope_of(
                row.organization_id,
                row.user_id,
                row.project_id,
                row.repository_id,
            )?,
            environment: row
                .environment
                .map(EnvironmentName::new)
                .transpose()
                .map_err(|_| StorageError::InvalidSecret)?,
            value: row.value,
            exposure: SecretExposure::parse(&row.exposure).ok_or(StorageError::InvalidSecret)?,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

fn scope_of(
    organization: Option<Uuid>,
    user: Option<Uuid>,
    project: Option<Uuid>,
    repository: Option<Uuid>,
) -> Result<SecretScope, StorageError> {
    match (organization, user, project, repository) {
        (Some(id), None, None, None) => Ok(SecretScope::Organization(OrganizationId(id))),
        (None, Some(id), None, None) => Ok(SecretScope::Owner(UserId(id))),
        (None, None, Some(id), None) => Ok(SecretScope::Project(ProjectId(id))),
        (None, None, None, Some(id)) => Ok(SecretScope::Repository(RepositoryId(id))),
        _ => Err(StorageError::InvalidSecret),
    }
}
