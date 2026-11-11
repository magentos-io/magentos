//! `GET /v1/changes/{change_id}/integration` handler.

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use magentos_contracts::ChangeId;

use crate::{auth::Caller, error::ApiError, state::AppState};

/// Reads where a change's integration stands: its pull request, the checks
/// observed on its result, the verdicts given, and the repository's policy.
pub(crate) async fn handler(
    State(state): State<AppState>,
    Path(change_id): Path<ChangeId>,
    caller: Caller,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .change_integration(change_id, caller.project_scope())
            .await?,
    ))
}
