//! `/v1/documents/*`: versioned documents of every kind (see
//! `magentos_contracts::versioning`): the head, the history, a diff, a
//! rollback, approval, and proposals.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    AccessScope, AnswerProposalRequest, DocumentKind, ProposeDocumentRequest,
    RollbackDocumentRequest, SaveDocumentRequest, ScopeRef, SetDocumentStatusRequest,
    ValidationError,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::Caller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

fn kind(raw: &str) -> Result<DocumentKind, ApiError> {
    raw.parse::<DocumentKind>().map_err(ApiError::validation)
}

/// Which scope a read is about.
#[derive(Deserialize)]
pub(crate) struct ScopeQuery {
    scope: Option<AccessScope>,
    id: Option<Uuid>,
    before: Option<i64>,
    limit: Option<u32>,
    from: Option<i64>,
    to: Option<i64>,
}

impl ScopeQuery {
    fn scope(&self) -> ScopeRef {
        ScopeRef {
            scope: self.scope.unwrap_or(AccessScope::Deployment),
            id: self.id,
        }
    }
}

/// `GET /blueprints`: the catalog of documents a deployment starts from.
pub(crate) async fn blueprints() -> impl IntoResponse {
    Json(magentos_contracts::ListBlueprintsResponse {
        blueprints: magentos_domain::blueprints::catalog(),
    })
}

/// `GET /documents/{kind}`: the documents of a kind that a scope holds.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(raw_kind): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .list_documents(kind(&raw_kind)?, query.scope())
            .await?,
    ))
}

/// `GET /documents/{kind}/{name}`: the head.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path((raw_kind, name)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .get_document(kind(&raw_kind)?, query.scope(), &name)
            .await?,
    ))
}

/// `GET /documents/{kind}/{name}/layers`: the approved documents above and at
/// the scope, widest first.
pub(crate) async fn layers(
    State(state): State<AppState>,
    Path((raw_kind, name)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .document_layers(kind(&raw_kind)?, query.scope(), &name)
            .await?,
    ))
}

/// `PUT /documents/{kind}/{name}`: saves a revision.
pub(crate) async fn save(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Path((raw_kind, name)): Path<(String, String)>,
    ApiJson(request): ApiJson<SaveDocumentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .save_document(&caller, kind(&raw_kind)?, &name, request, &idempotency_key)
            .await?,
    ))
}

/// `GET /documents/{kind}/{name}/revisions`: the history, newest first.
pub(crate) async fn revisions(
    State(state): State<AppState>,
    Path((raw_kind, name)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .list_revisions(
                kind(&raw_kind)?,
                query.scope(),
                &name,
                query.before,
                query.limit.unwrap_or(50),
            )
            .await?,
    ))
}

/// `GET /documents/{kind}/{name}/revisions/{revision}`.
pub(crate) async fn revision(
    State(state): State<AppState>,
    Path((raw_kind, name, revision)): Path<(String, String, i64)>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .get_revision(kind(&raw_kind)?, query.scope(), &name, revision)
            .await?,
    ))
}

/// `GET /documents/{kind}/{name}/diff?from=&to=`.
pub(crate) async fn diff(
    State(state): State<AppState>,
    Path((raw_kind, name)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let (Some(from), Some(to)) = (query.from, query.to) else {
        return Err(ApiError::validation(ValidationError::InvalidDocument(
            "a diff needs `from` and `to` revisions".to_owned(),
        )));
    };
    Ok(Json(
        state
            .store
            .diff_revisions(kind(&raw_kind)?, query.scope(), &name, from, to)
            .await?,
    ))
}

/// `POST /documents/{kind}/{name}/rollback`.
pub(crate) async fn rollback(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Path((raw_kind, name)): Path<(String, String)>,
    ApiJson(request): ApiJson<RollbackDocumentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .rollback_document(&caller, kind(&raw_kind)?, &name, request, &idempotency_key)
            .await?,
    ))
}

/// `POST /documents/{kind}/{name}/status`: approves or sends back to draft.
pub(crate) async fn set_status(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Path((raw_kind, name)): Path<(String, String)>,
    ApiJson(request): ApiJson<SetDocumentStatusRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .set_document_status(&caller, kind(&raw_kind)?, &name, request, &idempotency_key)
            .await?,
    ))
}

/// `GET /documents/{kind}/proposals`: the open proposals of a scope.
pub(crate) async fn proposals(
    State(state): State<AppState>,
    Path(raw_kind): Path<String>,
    Query(query): Query<ScopeQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .list_proposals(kind(&raw_kind)?, query.scope())
            .await?,
    ))
}

/// `POST /documents/{kind}/{name}/proposals`: proposes a revision.
pub(crate) async fn propose(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Path((raw_kind, name)): Path<(String, String)>,
    ApiJson(request): ApiJson<ProposeDocumentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let proposal = state
        .store
        .propose_document(&caller, kind(&raw_kind)?, &name, request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(proposal)))
}

/// `POST /documents/proposals/{proposal_id}/answer`: accepts or rejects.
pub(crate) async fn answer(
    State(state): State<AppState>,
    Caller(caller): Caller,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Path(proposal_id): Path<Uuid>,
    ApiJson(request): ApiJson<AnswerProposalRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .answer_proposal(&caller, proposal_id, request, &idempotency_key)
            .await?,
    ))
}
