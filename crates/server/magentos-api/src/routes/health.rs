//! Liveness and readiness endpoints.

use axum::{extract::State, http::StatusCode};

use crate::{error::ApiError, state::AppState};

/// Returns success when the API process can serve requests.
pub(crate) async fn health() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// Returns success when the API can reach PostgreSQL.
pub(crate) async fn ready(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    state.store.check_ready().await?;
    Ok(StatusCode::NO_CONTENT)
}
