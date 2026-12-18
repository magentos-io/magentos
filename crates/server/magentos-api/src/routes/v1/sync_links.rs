//! `/v1/{organizations|users|projects|repositories}/{id}/sync-links`
//! handlers (ADR 0017): an environment mirrored to or from an external
//! platform, with one source.
//!
//! The platform's calls and the vault's reads run here, outside any database
//! transaction. A run goes on past a failed step and says which failed, so one
//! name the platform refuses does not stop the rest.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{
    CreateSyncLinkRequest, EnvironmentName, ListSyncLinksResponse, SecretExposure, SecretName,
    SecretScope, SetVariableRequest, SyncAction, SyncDirection, SyncLinkResponse, SyncPlanResponse,
    SyncRunResponse, SyncStatus, SyncStep, validate_create_sync_link,
};
use magentos_domain::sync::{self, Action, Direction, Plan};
use magentos_providers::{RemoteTarget, SecretStoreError};

use super::secrets::ScopePath;
use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Lists the links of a scope.
pub(crate) async fn list(
    State(state): State<AppState>,
    path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListSyncLinksResponse {
        links: state.store.list_sync_links(path.scope()).await?,
    }))
}

/// Links an environment of the scope to a platform's repository.
pub(crate) async fn create(
    State(state): State<AppState>,
    path: ScopePath,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateSyncLinkRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_sync_link(&request).map_err(ApiError::validation)?;
    let link = state
        .store
        .create_sync_link(path.scope(), request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(link)))
}

/// Removes a link; what the platform holds stays.
pub(crate) async fn delete(
    State(state): State<AppState>,
    mut path: ScopePath,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let link_id = path.sync_link()?;
    Ok(Json(
        state
            .store
            .delete_sync_link(path.scope(), link_id, actor, &idempotency_key)
            .await?,
    ))
}

/// What a run would change, without changing anything.
pub(crate) async fn plan(
    State(state): State<AppState>,
    mut path: ScopePath,
) -> Result<impl IntoResponse, ApiError> {
    let link_id = path.sync_link()?;
    let link = state.store.get_sync_link(path.scope(), link_id).await?;
    let (plan, _) = compute(&state, path.scope(), &link).await?;
    Ok(Json(to_response(&plan)))
}

/// Applies a link's plan. The platform's variables and secrets, or Magentos's
/// variables, change according to the direction.
pub(crate) async fn run(
    State(state): State<AppState>,
    mut path: ScopePath,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    let scope = path.scope();
    let link_id = path.sync_link()?;
    let link = state.store.get_sync_link(scope, link_id).await?;
    let (plan, connection) = compute(&state, scope, &link).await?;
    let target = target(&link);
    let environment = link.environment.as_ref();

    let mut applied = 0u32;
    let mut failures = Vec::new();
    let mut record = |outcome: Result<(), String>, what: String| match outcome {
        Ok(()) => applied += 1,
        Err(message) => failures.push(format!("{what}: {message}")),
    };

    for step in &plan.variables {
        let what = format!("variable {}", step.name);
        let outcome = match (link.direction, &step.action) {
            (SyncDirection::Push, Action::Create(value) | Action::Update(value)) => connection
                .adapter
                .put_variable(&connection.context, &target, &step.name, value)
                .await
                .map_err(|error| error.to_string()),
            (SyncDirection::Push, Action::Delete) => connection
                .adapter
                .delete_variable(&connection.context, &target, &step.name)
                .await
                .map_err(|error| error.to_string()),
            (SyncDirection::Pull, Action::Create(value) | Action::Update(value)) => {
                match SecretName::new(step.name.clone()) {
                    Ok(name) => state
                        .store
                        .set_variable(
                            scope,
                            environment.cloned(),
                            name,
                            SetVariableRequest {
                                value: value.clone(),
                                exposure: SecretExposure::Harness,
                            },
                            actor,
                            &format!("{idempotency_key}:v:{}", step.name),
                        )
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error.to_string()),
                }
            }
            (SyncDirection::Pull, Action::Delete) => match SecretName::new(step.name.clone()) {
                Ok(name) => state
                    .store
                    .delete_variable(
                        scope,
                        environment.cloned(),
                        name,
                        actor,
                        &format!("{idempotency_key}:d:{}", step.name),
                    )
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            },
            _ => continue,
        };
        record(outcome, what);
    }

    for step in &plan.secrets {
        let what = format!("secret {}", step.name);
        let outcome = match (&step.action, link.direction) {
            (Action::Put, SyncDirection::Push) => {
                push_secret(&state, &connection, &target, scope, environment, &step.name).await
            }
            (Action::Delete, SyncDirection::Push) => connection
                .adapter
                .delete_secret(&connection.context, &target, &step.name)
                .await
                .map_err(|error| error.to_string()),
            // A pull cannot read a secret: the plan only names it.
            _ => continue,
        };
        record(outcome, what);
    }

    let status = if failures.is_empty() {
        SyncStatus::Ok
    } else {
        SyncStatus::Failed
    };
    let summary = (!failures.is_empty()).then(|| failures.join("; "));
    state
        .store
        .record_sync_run(link.id, status, summary.as_deref())
        .await?;
    Ok(Json(SyncRunResponse {
        plan: to_response(&plan),
        applied,
        failures,
    }))
}

/// Reads one secret from the vault and writes it to the platform.
async fn push_secret(
    state: &AppState,
    connection: &crate::state::EnvironmentTargetConnection,
    target: &RemoteTarget,
    scope: SecretScope,
    environment: Option<&EnvironmentName>,
    name: &str,
) -> Result<(), String> {
    let vault = state.secret_store().map_err(|error| error.to_string())?;
    let name = SecretName::new(name.to_owned()).map_err(|error| error.to_string())?;
    let value = vault
        .read(scope, environment, &name)
        .await
        .map_err(|error: SecretStoreError| error.to_string())?
        .ok_or_else(|| "the vault holds no value for it".to_owned())?;
    connection
        .adapter
        .put_secret(&connection.context, target, name.as_str(), &value)
        .await
        .map_err(|error| error.to_string())
}

fn target(link: &SyncLinkResponse) -> RemoteTarget {
    RemoteTarget {
        repository: link.repository.clone(),
        environment: link.remote_environment.clone(),
    }
}

/// The plan for a link and the connection it reads and writes through.
async fn compute(
    state: &AppState,
    scope: SecretScope,
    link: &SyncLinkResponse,
) -> Result<(Plan, crate::state::EnvironmentTargetConnection), ApiError> {
    let connection = state
        .environment_target_connection(link.connection_id)
        .await?;
    let remote = connection
        .adapter
        .read(&connection.context, &target(link))
        .await?;
    let same = |environment: &Option<EnvironmentName>| environment == &link.environment;
    let local_variables: Vec<(String, String)> = state
        .store
        .list_variables(scope)
        .await?
        .into_iter()
        .filter(|variable| same(&variable.environment))
        .map(|variable| (variable.name.to_string(), variable.value))
        .collect();
    let local_secrets: Vec<String> = state
        .store
        .list_secrets(scope)
        .await?
        .into_iter()
        .filter(|secret| same(&secret.environment))
        .map(|secret| secret.name.to_string())
        .collect();
    let remote_variables: Vec<(String, String)> = remote
        .variables
        .into_iter()
        .map(|variable| (variable.name, variable.value))
        .collect();
    let plan = sync::plan(
        match link.direction {
            SyncDirection::Push => Direction::Push,
            SyncDirection::Pull => Direction::Pull,
        },
        link.prune,
        &local_variables,
        &local_secrets,
        &remote_variables,
        &remote.secrets,
    );
    Ok((plan, connection))
}

fn to_response(plan: &Plan) -> SyncPlanResponse {
    let convert = |steps: &[sync::Step]| {
        steps
            .iter()
            .map(|step| {
                let (action, value) = match &step.action {
                    Action::Create(value) => (SyncAction::Create, Some(value.clone())),
                    Action::Update(value) => (SyncAction::Update, Some(value.clone())),
                    Action::Delete => (SyncAction::Delete, None),
                    Action::Put => (SyncAction::Put, None),
                    Action::Missing => (SyncAction::Missing, None),
                };
                SyncStep {
                    name: step.name.clone(),
                    action,
                    value,
                }
            })
            .collect()
    };
    SyncPlanResponse {
        variables: convert(&plan.variables),
        secrets: convert(&plan.secrets),
    }
}
