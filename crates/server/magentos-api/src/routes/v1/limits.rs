//! `GET /v1/limits`: the limits that apply at a repository.

use axum::{
    Json,
    extract::{Query, State},
    response::IntoResponse,
};
use magentos_contracts::{EffectiveLimitsResponse, Principal, RepositoryId};
use serde::Deserialize;

use crate::{auth::Caller, error::ApiError, state::AppState};

/// Which repository.
#[derive(Deserialize)]
pub(crate) struct LimitsQuery {
    repository_id: RepositoryId,
}

/// The limits in force at a repository, with the built-in values filled in.
/// An agent asks about the repositories of its own project.
pub(crate) async fn effective(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Query(query): Query<LimitsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    if let Principal::Agent(agent) = caller {
        let chain = state
            .store
            .scope_chain(magentos_contracts::ScopeRef::repository(
                query.repository_id.0,
            ))
            .await?;
        if !chain.covers(&magentos_contracts::ScopeRef::project(agent.project_id.0)) {
            return Err(ApiError::Forbidden(
                "an agent asks about the repositories of its own project".into(),
            ));
        }
    }
    let (limits, revision) = state.store.effective_limits(query.repository_id).await?;
    Ok(Json(EffectiveLimitsResponse { limits, revision }))
}
