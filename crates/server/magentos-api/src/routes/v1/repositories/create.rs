//! `POST /v1/repositories` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateRepositoryRequest, capability, validate_required};

use crate::{auth::CallerGrants, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Registers a Git repository under an existing project.
pub(crate) async fn handler(
    State(state): State<AppState>,
    grants: CallerGrants,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateRepositoryRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    let location = state.store.project_location(request.project_id).await?;
    grants.require(capability::CATALOG_MANAGE, location)?;
    // A connection holds credentials and is not scoped to a project yet:
    // naming one stays with the deployment.
    if request.connection_id.is_some() {
        grants.require(capability::CATALOG_MANAGE, None)?;
    }
    let repository = state
        .store
        .create_repository(request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(repository)))
}
