//! `POST /v1/projects` handler.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use magentos_contracts::{CreateProjectRequest, ProjectOwner, capability, validate_required};

use crate::{auth::CallerGrants, error::ApiError, idempotency::IdempotencyKey, state::AppState};

/// Creates a project that owns repositories and future policies.
pub(crate) async fn handler(
    State(state): State<AppState>,
    grants: CallerGrants,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<CreateProjectRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_required("name", &request.name).map_err(ApiError::validation)?;
    // A project of an organization is the organization's to create; one that
    // a user owns belongs to no organization, so only the deployment may.
    let location = match request.owner {
        ProjectOwner::Organization(organization) => {
            state.store.organization_location(organization).await?
        }
        ProjectOwner::User(_) => None,
    };
    grants.require(capability::CATALOG_MANAGE, location)?;
    let project = state
        .store
        .create_project(request, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(project)))
}
