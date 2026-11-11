//! `GET /v1/repositories/{repository_id}/head` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{RepositoryHeadResponse, RepositoryId};
use magentos_providers::ProviderError;

use crate::{error::ApiError, state::AppState};

/// Reads where the repository's default ref points on its Git host. Nothing
/// is stored: the host is asked each time.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(repository_id): Path<RepositoryId>,
) -> Result<impl IntoResponse, ApiError> {
    let repository = state.store.get_repository(repository_id).await?;
    let connection_id = repository.connection_id.ok_or_else(|| {
        ProviderError::Unsupported("the repository has no connection to its Git host".to_owned())
    })?;
    let host = state.git_host_connection(connection_id).await?;
    let target = host.adapter.repository_target(&repository.git_remote_url)?;
    let branch = repository
        .default_ref
        .strip_prefix("refs/heads/")
        .unwrap_or(&repository.default_ref);
    let sha = host
        .adapter
        .branch_head(&host.context, &target, branch)
        .await?;
    Ok(Json(RepositoryHeadResponse {
        repository_id,
        git_ref: repository.default_ref,
        sha,
        connection_id,
        target,
    }))
}
