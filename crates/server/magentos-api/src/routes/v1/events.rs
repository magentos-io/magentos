//! `/v1/events`: the event history, in pages, for services that rebuild what
//! the bus no longer retains, such as the analytics service's backfill.

use axum::{
    Json,
    extract::{Query, State},
    response::IntoResponse,
};
use magentos_contracts::{ListEventsQuery, validate_list_events};

use crate::{error::ApiError, state::AppState};

/// Reads the events recorded after `after`, oldest first.
pub(crate) async fn list(
    State(state): State<AppState>,
    Query(query): Query<ListEventsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let limit = validate_list_events(&query).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .events_after(query.after.unwrap_or(0), limit)
            .await?,
    ))
}
