//! Tenant resource handlers.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use magentos_contracts::{
    CreateTenantRequest, ListTenantsResponse, TenantId, validate_create_tenant,
};

use crate::{error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// `POST /v1/tenants`: creates a tenant that can hold organizations.
pub(crate) async fn create(
    State(state): State<AppState>,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_create_tenant(&request).map_err(ApiError::validation)?;
    let tenant = state.store.create_tenant(request, &idempotency_key).await?;
    Ok((StatusCode::CREATED, Json(tenant)))
}

/// `GET /v1/tenants`: lists tenants, oldest first.
pub(crate) async fn list(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListTenantsResponse {
        tenants: state.store.list_tenants().await?,
    }))
}

/// `GET /v1/tenants/{tenant_id}`: one tenant.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(tenant_id): Path<TenantId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_tenant(tenant_id).await?))
}
