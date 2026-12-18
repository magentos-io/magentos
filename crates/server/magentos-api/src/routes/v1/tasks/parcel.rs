//! `GET /v1/tasks/{task_id}/parcel?lease_epoch=&recipient=` handler.
//!
//! Everything the agent holding a task's lease receives, in one answer made of
//! typed parts (ADR 0014). With `recipient`, the runner's public key for the
//! attempt, the secrets come sealed to it (ADR 0015): a token used from
//! another machine receives values it cannot open. Never cached.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::header::CACHE_CONTROL,
    response::IntoResponse,
};
use magentos_contracts::{
    ParcelCache, ParcelPart, ParcelPartName, ParcelPartStatus, ParcelSecrets, TaskId,
    TaskParcelQuery, TaskParcelResponse, TaskSecret, parse_recipient, parse_signature,
    recipient_message, validate_lease_epoch,
};
use magentos_crypto::{Context, seal_to, verify_host_signature};
use magentos_storage::StorageError;

use super::secrets::read_values;
use crate::{auth::AgentCaller, error::ApiError, state::AppState};

/// Returns the task's parcel to the lease holder.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    Query(query): Query<TaskParcelQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(query.lease_epoch).map_err(ApiError::validation)?;
    let recipient = query
        .recipient
        .as_deref()
        .map(|hex| {
            parse_recipient(hex)
                .ok_or_else(|| ApiError::validation("recipient is 64 hexadecimal characters"))
        })
        .transpose()?;

    // The environment part: failing here (an expired lease, a task of another
    // project) fails the whole parcel, as it did when asked for alone.
    let delivered = state
        .store
        .task_environment(task_id, agent, query.lease_epoch)
        .await?;

    let mut parts = vec![part(
        ParcelPartName::Environment,
        true,
        ParcelCache::Revalidate,
        ParcelPartStatus::Ok,
        None,
    )];

    // An environment that asks for a trusted host gets its secrets only
    // sealed to a key that host certified (ADR 0015); the vault is not even
    // read otherwise.
    let withheld = if delivered.secrets_need_trusted_host && !delivered.secrets.is_empty() {
        certificate_problem(&state, task_id, agent.agent_id, &query, recipient.as_ref()).await?
    } else {
        None
    };
    let (secrets, secrets_status, secrets_message) = if let Some(reason) = withheld {
        (Vec::new(), ParcelPartStatus::Withheld, Some(reason))
    } else {
        match read_values(&state, task_id, agent, query.lease_epoch, delivered.secrets).await {
            Ok(secrets) => (secrets, ParcelPartStatus::Ok, None),
            Err(ApiError::SecretsDisabled) => (Vec::new(), ParcelPartStatus::Disabled, None),
            Err(error) => return Err(error),
        }
    };
    parts.push(part(
        ParcelPartName::Secrets,
        true,
        ParcelCache::Never,
        secrets_status,
        secrets_message,
    ));

    // Skills help and are not required: a failure leaves the task to go on.
    let (skills, skills_status, skills_message) = match state
        .store
        .task_skills(task_id, agent, query.lease_epoch)
        .await
    {
        Ok(delivered) => (delivered.skills, ParcelPartStatus::Ok, None),
        Err(error) => (
            Vec::new(),
            ParcelPartStatus::Failed,
            Some(error.to_string()),
        ),
    };
    parts.push(part(
        ParcelPartName::Skills,
        false,
        ParcelCache::Revalidate,
        skills_status,
        skills_message,
    ));

    Ok((
        [(CACHE_CONTROL, "no-store")],
        Json(TaskParcelResponse {
            environment: delivered.selected,
            variables: delivered.variables,
            secrets: package(task_id, query.lease_epoch, recipient, secrets)?,
            skills,
            parts,
        }),
    ))
}

/// Why the secrets cannot go to this caller, or `None` when its key is
/// certified by a trusted host: the runner signed the key it asks to seal to
/// with the identity key of the host its agent runs on, and an operator trusts
/// that host.
async fn certificate_problem(
    state: &AppState,
    task_id: TaskId,
    agent: magentos_contracts::AgentId,
    query: &TaskParcelQuery,
    recipient: Option<&[u8; 32]>,
) -> Result<Option<String>, ApiError> {
    let (Some(recipient_hex), Some(_), Some(signature)) = (
        query.recipient.as_deref(),
        recipient,
        query.signature.as_deref().and_then(parse_signature),
    ) else {
        return Ok(Some(
            "this environment sends secrets only to a trusted host: ask with a key the host signed"
                .to_owned(),
        ));
    };
    let Some((host_key, trusted)) = state.store.agent_host_key(agent).await? else {
        return Ok(Some(
            "the agent's host has registered no identity key".to_owned(),
        ));
    };
    if !trusted {
        return Ok(Some("the agent's host is not trusted".to_owned()));
    }
    let message = recipient_message(task_id, query.lease_epoch, recipient_hex);
    if verify_host_signature(&host_key, &message, &signature).is_err() {
        return Ok(Some(
            "the key was not signed by the agent's host".to_owned(),
        ));
    }
    Ok(None)
}

fn part(
    name: ParcelPartName,
    needed: bool,
    cache: ParcelCache,
    status: ParcelPartStatus,
    message: Option<String>,
) -> ParcelPart {
    ParcelPart {
        name,
        needed,
        cache,
        status,
        message,
    }
}

/// The secrets as they travel: in the clear without a recipient, else sealed
/// to its key and bound to the task and lease, so the same bytes open nowhere
/// else.
fn package(
    task_id: TaskId,
    lease_epoch: i64,
    recipient: Option<[u8; 32]>,
    secrets: Vec<TaskSecret>,
) -> Result<ParcelSecrets, ApiError> {
    let Some(recipient) = recipient else {
        return Ok(ParcelSecrets::Plain { secrets });
    };
    let plaintext = serde_json::to_vec(&secrets).map_err(StorageError::from)?;
    let context = Context::new("parcel.secrets")
        .with(task_id.0.to_string())
        .with(lease_epoch.to_string());
    let sealed = seal_to(&recipient, &context, &plaintext);
    Ok(ParcelSecrets::Sealed {
        ephemeral_public: hex(&sealed.ephemeral_public),
        envelope: hex(sealed.envelope.as_bytes()),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
