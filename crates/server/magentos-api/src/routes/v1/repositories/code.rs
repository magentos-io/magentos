//! `GET /v1/repositories/{repository_id}/tree` and `/file` handlers: a
//! repository's directories and files at a commit, read from its Git host.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    response::IntoResponse,
};
use magentos_contracts::{
    CodeEntryResponse, CodeFileResponse, CodeQuery, CodeTreeResponse, MAX_CODE_FILE_BYTES,
    RepositoryId, validate_branch_name, validate_code_path, validate_git_sha,
};
use magentos_providers::ProviderError;

use crate::{error::ApiError, state::AppState, state::GitHostConnection};

/// Lists a directory. Nothing is stored: the host is asked each time.
pub(crate) async fn tree(
    State(state): State<AppState>,
    Path(repository_id): Path<RepositoryId>,
    query: Result<Query<CodeQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_code_path(&query.path).map_err(ApiError::validation)?;
    let source = resolve(&state, repository_id, &query).await?;

    let directory = source
        .host
        .adapter
        .read_directory(
            &source.host.context,
            &source.target,
            &source.commit_sha,
            &query.path,
        )
        .await?;
    Ok(Json(CodeTreeResponse {
        repository_id,
        commit_sha: source.commit_sha,
        path: query.path,
        entries: directory
            .entries
            .into_iter()
            .map(|entry| CodeEntryResponse {
                name: entry.name,
                path: entry.path,
                kind: entry.kind,
                size: entry.size,
                sha: entry.sha,
            })
            .collect(),
        truncated: directory.truncated,
    }))
}

/// Reads one file as text, or says why it cannot be shown.
pub(crate) async fn file(
    State(state): State<AppState>,
    Path(repository_id): Path<RepositoryId>,
    query: Result<Query<CodeQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_code_path(&query.path).map_err(ApiError::validation)?;
    let source = resolve(&state, repository_id, &query).await?;

    let file = source
        .host
        .adapter
        .read_file(
            &source.host.context,
            &source.target,
            &source.commit_sha,
            &query.path,
            MAX_CODE_FILE_BYTES,
        )
        .await?;
    Ok(Json(CodeFileResponse {
        repository_id,
        commit_sha: source.commit_sha,
        path: query.path,
        sha: file.sha,
        size: file.size,
        content: file.content,
        omitted: file.omitted,
    }))
}

/// Where a read goes: the host, its name for the repository, and the commit
/// every page of the browse is pinned to.
struct Source {
    host: GitHostConnection,
    target: String,
    commit_sha: String,
}

/// Finds the repository's host and pins the requested ref to a commit.
///
/// A full SHA is used as it is. A branch is resolved once, here, so the
/// listing and the files a client then opens describe one tree even if the
/// branch moves in between.
async fn resolve(
    state: &AppState,
    repository_id: RepositoryId,
    query: &CodeQuery,
) -> Result<Source, ApiError> {
    let repository = state.store.get_repository(repository_id).await?;
    let connection_id = repository.connection_id.ok_or_else(|| {
        ProviderError::Unsupported("the repository has no connection to its Git host".to_owned())
    })?;
    let host = state.git_host_connection(connection_id).await?;
    let target = host.adapter.repository_target(&repository.git_remote_url)?;

    let requested = query.git_ref.as_deref().unwrap_or(&repository.default_ref);
    let requested = requested.strip_prefix("refs/heads/").unwrap_or(requested);
    let commit_sha = if validate_git_sha(requested).is_ok() {
        requested.to_ascii_lowercase()
    } else {
        validate_branch_name(requested).map_err(ApiError::validation)?;
        host.adapter
            .branch_head(&host.context, &target, requested)
            .await?
    };
    Ok(Source {
        host,
        target,
        commit_sha,
    })
}
