//! `GET /v1/tasks/{task_id}/secrets?lease_epoch=` handler.
//!
//! Only the agent holding the task's lease reads the values. The answer is
//! never stored: a read takes no idempotency key, and `Cache-Control:
//! no-store` keeps it out of caches.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::header::CACHE_CONTROL,
    response::IntoResponse,
};
use futures_util::{StreamExt, TryStreamExt, stream};
use magentos_contracts::{
    AgentPrincipal, TaskId, TaskSecret, TaskSecretsQuery, TaskSecretsResponse, validate_lease_epoch,
};
use magentos_storage::TaskSecretRef;

use crate::{auth::AgentCaller, error::ApiError, state::AppState};

/// Vault reads in flight at once for one request.
const PARALLEL_READS: usize = 8;

/// Returns the secrets of the task's repository, project, and project owner,
/// and those of its agent environment when agents may read them, with their
/// values, to the lease holder.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    Query(query): Query<TaskSecretsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(query.lease_epoch).map_err(ApiError::validation)?;
    state.secret_store()?;
    let wanted = state
        .store
        .task_secrets(task_id, agent, query.lease_epoch)
        .await?;
    let secrets = read_values(&state, task_id, agent, query.lease_epoch, wanted).await?;
    Ok((
        [(CACHE_CONTROL, "no-store")],
        Json(TaskSecretsResponse { secrets }),
    ))
}

/// Reads the values of `wanted` from the vault and records the read. A secret
/// whose value is gone is left out. Without secrets there is no vault call,
/// so a deployment with no vault still serves variables.
pub(crate) async fn read_values(
    state: &AppState,
    task_id: TaskId,
    agent: AgentPrincipal,
    lease_epoch: i64,
    wanted: Vec<TaskSecretRef>,
) -> Result<Vec<TaskSecret>, ApiError> {
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let vault = state.secret_store()?;
    // Every environment secret of one fetch belongs to the same environment.
    let environment = wanted.iter().find_map(|secret| secret.environment.clone());
    let read: Vec<_> = stream::iter(wanted)
        .map(|secret| async move {
            let value = vault
                .read(secret.scope, secret.environment.as_ref(), &secret.name)
                .await?;
            Ok::<_, ApiError>((secret, value))
        })
        .buffered(PARALLEL_READS)
        .try_collect()
        .await?;
    let mut secrets = Vec::with_capacity(read.len());
    for (secret, value) in read {
        let Some(value) = value else {
            // Deleted from the vault by a delete whose record has not
            // followed yet: it is about to go.
            tracing::warn!(name = %secret.name, "the vault holds no value for a recorded secret");
            continue;
        };
        secrets.push(TaskSecret {
            name: secret.name,
            value,
            exposure: secret.exposure,
            scope: secret.scope,
        });
    }
    if !secrets.is_empty() {
        let names: Vec<_> = secrets.iter().map(|secret| secret.name.clone()).collect();
        state
            .store
            .record_secret_read(task_id, agent, lease_epoch, environment.as_ref(), &names)
            .await?;
    }
    Ok(secrets)
}
