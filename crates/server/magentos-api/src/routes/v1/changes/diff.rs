//! `GET /v1/changes/{change_id}/diff` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::{ChangeCommitResponse, ChangeDiffResponse, ChangeId, ChangedFileResponse};
use magentos_providers::ProviderError;

use crate::{auth::Caller, error::ApiError, state::AppState};

/// Reads what a change does to its base, as the repository's Git host
/// compares the two commits. Nothing is stored: the host is asked each time.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(change_id): Path<ChangeId>,
    caller: Caller,
) -> Result<impl IntoResponse, ApiError> {
    // Read first with the caller's scope, so another project's change is not found.
    let change = state
        .store
        .get_proposed_change(change_id, caller.project_scope())
        .await?;
    let target = state.store.integration_target(change_id).await?;
    let connection_id = target.connection_id.ok_or_else(|| {
        ProviderError::Unsupported("the repository has no connection to its Git host".to_owned())
    })?;
    let host = state.git_host_connection(connection_id).await?;
    let repository = host.adapter.repository_target(&target.git_remote_url)?;
    let comparison = host
        .adapter
        .compare(
            &host.context,
            &repository,
            &change.base_sha,
            &change.result_sha,
        )
        .await?;
    Ok(Json(ChangeDiffResponse {
        base_sha: change.base_sha,
        result_sha: change.result_sha,
        commits: comparison
            .commits
            .into_iter()
            .map(|commit| ChangeCommitResponse {
                sha: commit.sha,
                summary: commit.summary,
                author: commit.author,
            })
            .collect(),
        files: comparison
            .files
            .into_iter()
            .map(|file| ChangedFileResponse {
                path: file.path,
                status: file.status,
                additions: file.additions,
                deletions: file.deletions,
                patch: file.patch,
            })
            .collect(),
        truncated: comparison.truncated,
    }))
}
