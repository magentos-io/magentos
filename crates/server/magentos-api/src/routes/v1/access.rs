//! `/v1/access/*`: capabilities, grants, agents' requests for them, and the
//! setting that lets agents ask. Every decision is
//! `magentos_domain::access`'s; these handlers carry arguments and answers.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    AccessScope, CanRequest, CanResponse, CapabilityInfo, CapabilityListResponse,
    CapabilityRequest, DelegationResponse, DelegationSetting, GrantListResponse, GrantRequest,
    GrantSubject, Principal, RequestAnswer, RequestListResponse, RequestStatus, ScopeRef,
    UserPrincipal,
};
use magentos_domain::access::Registry;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

fn registry(state: &AppState) -> Registry {
    Registry::built_in()
        .with_module(magentos_contracts::MODULE_SHELL, state.shell_enabled)
        .with_module(magentos_contracts::MODULE_SECRETS, state.secrets.is_some())
}

/// `GET /capabilities`: every capability the deployment declares.
pub(crate) async fn capabilities(State(state): State<AppState>) -> impl IntoResponse {
    let registry = registry(&state);
    Json(CapabilityListResponse {
        capabilities: registry
            .descriptors()
            .iter()
            .filter(|descriptor| registry.module_on(descriptor.module))
            .map(CapabilityInfo::from)
            .collect(),
    })
}

/// `POST /can`: may the caller, or for an administrator someone else, use a
/// capability, and what decided.
pub(crate) async fn can(
    State(state): State<AppState>,
    Caller(caller): Caller,
    ApiJson(request): ApiJson<CanRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = match request.subject {
        None => caller,
        Some(_) if !caller.administers() => {
            return Err(ApiError::Forbidden(
                "only an administrator asks about someone else".into(),
            ));
        }
        Some(GrantSubject::User(user_id)) => Principal::User(UserPrincipal {
            user_id,
            admin: request.admin,
        }),
        Some(GrantSubject::Agent(agent)) => state.store.agent_principal(agent).await?,
    };
    let scope = request.scope.unwrap_or(ScopeRef::DEPLOYMENT);
    let chain = state.store.scope_chain(scope).await?;
    let decision = state
        .store
        .decide_access(
            &principal,
            &request.capability,
            &request.params,
            scope,
            state.shell_enabled,
            state.secrets.is_some(),
        )
        .await?;
    Ok(Json(CanResponse { decision, chain }))
}

/// Which grants `GET /grants` lists.
#[derive(Deserialize)]
pub(crate) struct GrantQuery {
    subject_kind: Option<String>,
    subject_id: Option<Uuid>,
}

/// `GET /grants`: live grants, of one subject when named.
pub(crate) async fn list_grants(
    State(state): State<AppState>,
    Query(query): Query<GrantQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let subject = match (query.subject_kind.as_deref(), query.subject_id) {
        (Some("user"), Some(id)) => Some(GrantSubject::User(magentos_contracts::UserId(id))),
        (Some("agent"), Some(id)) => Some(GrantSubject::Agent(magentos_contracts::AgentId(id))),
        (None, None) => None,
        _ => {
            return Err(ApiError::validation(
                magentos_contracts::ValidationError::InvalidAccess(
                    "subject_kind is user or agent, and comes with subject_id".into(),
                ),
            ));
        }
    };
    Ok(Json(GrantListResponse {
        grants: state.store.list_grants(subject).await?,
    }))
}

/// `POST /grants`: grants a capability.
pub(crate) async fn grant(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<GrantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(
            state
                .store
                .grant_access(&caller, request, &idempotency_key)
                .await?,
        ),
    ))
}

/// `DELETE /grants/{grant_id}`: revokes a grant at once.
pub(crate) async fn revoke(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Path(grant_id): Path<Uuid>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .revoke_grant(&caller, grant_id, &idempotency_key)
            .await?,
    ))
}

/// Which requests `GET /requests` lists.
#[derive(Deserialize)]
pub(crate) struct RequestQuery {
    status: Option<String>,
}

/// `GET /requests`: requests, an administrator's all of them and an agent's
/// its own.
pub(crate) async fn list_requests(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Query(query): Query<RequestQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let status = match query.status.as_deref() {
        None => None,
        Some(name) => Some(RequestStatus::parse(name).ok_or_else(|| {
            ApiError::validation(magentos_contracts::ValidationError::InvalidAccess(format!(
                "unknown status `{name}`"
            )))
        })?),
    };
    let agent = match caller {
        Principal::Agent(agent) => Some(agent.agent_id),
        _ => None,
    };
    Ok(Json(RequestListResponse {
        requests: state.store.list_requests(status, agent).await?,
    }))
}

/// `GET /requests/{request_id}`: one request; an agent sees only its own.
pub(crate) async fn get_request(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Path(request_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let request = state.store.get_request(request_id).await?;
    if let Principal::Agent(agent) = caller
        && agent.agent_id != request.agent_id
    {
        return Err(ApiError::Forbidden(
            "an agent reads only its own requests".into(),
        ));
    }
    Ok(Json(request))
}

/// `POST /requests`: an agent asks for a capability it lacks.
pub(crate) async fn request(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CapabilityRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(
            state
                .store
                .request_access(&caller, request, &idempotency_key)
                .await?,
        ),
    ))
}

/// `POST /requests/{request_id}/answer`: approves, narrows, or denies.
pub(crate) async fn answer(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Path(request_id): Path<Uuid>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(answer): ApiJson<RequestAnswer>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .answer_request(&caller, request_id, answer, &idempotency_key)
            .await?,
    ))
}

/// Which scope `GET /delegation` is about.
#[derive(Deserialize)]
pub(crate) struct ScopeQuery {
    scope: Option<AccessScope>,
    id: Option<Uuid>,
}

/// `GET /delegation`: whether agents may ask at a scope.
pub(crate) async fn get_delegation(
    State(state): State<AppState>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let scope = ScopeRef {
        scope: query.scope.unwrap_or(AccessScope::Deployment),
        id: query.id,
    };
    let (settings, enabled) = state.store.delegation_at(scope).await?;
    Ok(Json(DelegationResponse { settings, enabled }))
}

/// `PUT /delegation`: switches agent requests on or off at a scope.
pub(crate) async fn set_delegation(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(setting): ApiJson<DelegationSetting>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .set_delegation(&caller, setting, &idempotency_key)
            .await?,
    ))
}
