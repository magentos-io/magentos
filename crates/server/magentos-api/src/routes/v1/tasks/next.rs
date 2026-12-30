//! `POST /v1/tasks/next` handler.

use std::time::Duration;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::IntoResponse,
};
use magentos_analytics_client::AnalyticsClient;
use magentos_contracts::{EstimateQuery, NextTaskRequest};
use magentos_domain::loop_def::Advice;

use crate::{
    auth::AgentCaller, error::ApiError, idempotency::IdempotencyKey, json::ApiJson, state::AppState,
};

/// Facts older than this are not weighed when choosing a loop.
const MAX_LAG: Duration = Duration::from_secs(300);

/// Claims the next eligible task for the calling agent, or replays the prior
/// result for the supplied idempotency key. The claim pins the loop the
/// attempt runs: the selection's choice, sampled among the loops analytics
/// knows when it is deployed and answers.
pub(crate) async fn handler(
    State(state): State<AppState>,
    AgentCaller(agent): AgentCaller,
    headers: HeaderMap,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<NextTaskRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let mut next = state
        .store
        .next_task(agent, request, &idempotency_key)
        .await?;
    if let Some(claimed) = &mut next.claimed {
        // Network I/O, outside any transaction; `None` means rules and default.
        let advice = loop_advice(&state, &headers, claimed).await;
        let seed = u64::try_from(claimed.lease.lease_epoch).unwrap_or_default()
            ^ claimed.lease.task_id.0.as_u128() as u64;
        claimed.attempt_loop = Some(
            state
                .store
                .pin_loop(
                    claimed.lease.task_id,
                    claimed.lease.lease_epoch,
                    &advice,
                    seed,
                )
                .await?,
        );
    }
    Ok((StatusCode::OK, Json(next)))
}

async fn loop_advice(
    state: &AppState,
    headers: &HeaderMap,
    claimed: &magentos_contracts::ClaimedTask,
) -> Vec<Advice> {
    let Some(url) = state.analytics_url.clone() else {
        return Vec::new();
    };
    let Some(token) = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return Vec::new();
    };
    let query = EstimateQuery {
        project: Some(claimed.task.project_id),
        repository: Some(claimed.task.repository.id),
        agent: None,
    };
    AnalyticsClient::new(url, token.trim())
        .recommend_loops(&query, MAX_LAG)
        .await
        .map(|answer| {
            answer
                .loops
                .into_iter()
                .map(|outcome| Advice {
                    name: outcome.name,
                    alpha: outcome.alpha,
                    beta: outcome.beta,
                    sufficient: outcome.sufficient,
                })
                .collect()
        })
        .unwrap_or_default()
}
