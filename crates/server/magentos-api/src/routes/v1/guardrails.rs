//! `/v1/guardrails/{scope}/{id}`: the rules the control plane enforces on
//! what agents may do, per organisation, project, or repository.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{
    GuardrailScope, GuardrailSet, GuardrailWarning, SimulateGuardrailsRequest,
    ValidateGuardrailsRequest, ValidateGuardrailsResponse,
};
use magentos_domain::guardrails::{self, Facts};
use magentos_worker::guardrails::decision_response;
use uuid::Uuid;

use crate::{
    auth::ActingUser, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// `GET`: the scope's latest guardrails, or an empty set as version 0.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path((scope, scope_id)): Path<(GuardrailScope, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_guardrails(scope, scope_id).await?))
}

/// `PUT`: sets the scope's guardrails, as a new version unless they equal the
/// latest.
pub(crate) async fn set(
    State(state): State<AppState>,
    Path((scope, scope_id)): Path<(GuardrailScope, Uuid)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(document): ApiJson<GuardrailSet>,
) -> Result<impl IntoResponse, ApiError> {
    document.validate().map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .set_guardrails(scope, scope_id, document, actor, &idempotency_key)
            .await?,
    ))
}

/// `POST /v1/guardrails/validate`: reads JSON or YAML and says what is wrong
/// with it, if anything. Writes nothing, and a bad document is an answer, not
/// an error.
pub(crate) async fn validate(
    ApiJson(request): ApiJson<ValidateGuardrailsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(match GuardrailSet::parse(&request.document) {
        Ok(document) => ValidateGuardrailsResponse {
            valid: true,
            error: None,
            warnings: guardrails::lint(&document)
                .into_iter()
                .map(|finding| GuardrailWarning {
                    guardrail: finding.guardrail,
                    path: finding.path,
                    message: finding.message.to_owned(),
                })
                .collect(),
            document: Some(document),
        },
        Err(error) => ValidateGuardrailsResponse {
            valid: false,
            error: Some(error.to_string()),
            document: None,
            warnings: Vec::new(),
        },
    }))
}

/// `POST /v1/guardrails/simulate`: what the guardrails in force, or a draft in
/// place of the scope's own, would decide for a change. Writes nothing.
pub(crate) async fn simulate(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<SimulateGuardrailsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(draft) = &request.draft {
        draft.validate().map_err(ApiError::validation)?;
    }
    let mut in_force = state
        .store
        .effective_guardrails(request.scope, request.scope_id)
        .await?;
    let mut sets: Vec<GuardrailSet> = Vec::new();
    for found in in_force.drain(..) {
        if found.scope == request.scope && request.draft.is_some() {
            continue;
        }
        sets.push(found.document);
    }
    sets.extend(request.draft.clone());
    let facts = Facts {
        moment: request.moment,
        target_ref: request.target_ref,
        paths: request.paths,
        lines_changed: request.lines_changed,
        actor: request.actor,
        checks: request.checks,
    };
    let references: Vec<&GuardrailSet> = sets.iter().collect();
    Ok(Json(decision_response(guardrails::evaluate(
        &references,
        &facts,
    ))))
}
