//! `POST /analytics/v1/events`: what an agent's runner reports about its
//! attempts.
//!
//! Runners are untrusted, so a report is accepted only from the agent that
//! holds the attempt, and only within its lease: from the claim to its end,
//! or to now while it runs, give or take [`CLOCK_SKEW`]. It becomes a
//! CloudEvent whose `source` is the agent, applied with `trust = reported`;
//! no decision rests on it (docs/adr/0004).

use chrono::{DateTime, Duration, Utc};
use magentos_auth_token::TokenKind;
use magentos_contracts::{
    EventEnvelope, MRN_PREFIX, ReportEventsRequest, ReportEventsResponse, ReportOutcome,
    ReportedEvent, ReportedEventResult, Trust, validate_report_events,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    auth::Caller,
    error::AnalyticsError,
    pipeline::{Applied, Pipeline},
    projections::AGENT_SOURCE_PREFIX,
};

/// How far a runner's clock may stray from the control plane's.
pub const CLOCK_SKEW: Duration = Duration::minutes(2);

/// What the analytics service knows of an attempt.
#[derive(sqlx::FromRow)]
struct Attempt {
    agent_id: Option<Uuid>,
    claimed_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
}

/// Records the reports of `request` from `caller`, each on its own, and says
/// what became of each.
pub async fn report(
    pool: &PgPool,
    pipeline: &Pipeline,
    caller: &Caller,
    request: ReportEventsRequest,
) -> Result<ReportEventsResponse, AnalyticsError> {
    if caller.claims.kind != TokenKind::Agent {
        return Err(AnalyticsError::Forbidden(
            "only an agent's runner reports its attempts".to_owned(),
        ));
    }
    let agent = caller.claims.subject_id().ok_or_else(|| {
        AnalyticsError::Unauthenticated("an agent token names its agent".to_owned())
    })?;
    validate_report_events(&request)?;
    let now = Utc::now();
    let mut results = Vec::with_capacity(request.events.len());
    for event in request.events {
        let id = event.id;
        let (outcome, reason) = match judge(pool, agent, &event, now).await? {
            Err((outcome, reason)) => (outcome, Some(reason)),
            Ok(()) => match pipeline
                .apply(envelope(agent, event), Trust::Reported)
                .await
            {
                Ok(Applied::New) => (ReportOutcome::Accepted, None),
                Ok(Applied::Repeat) => (ReportOutcome::Duplicate, None),
                Ok(Applied::DeadLettered) => (
                    ReportOutcome::Refused,
                    Some("its payload was refused".to_owned()),
                ),
                Err(error) => return Err(AnalyticsError::Database(error.0)),
            },
        };
        results.push(ReportedEventResult {
            id,
            outcome,
            reason,
        });
    }
    Ok(ReportEventsResponse { results })
}

/// Whether `agent` may report `event`, or what becomes of it.
async fn judge(
    pool: &PgPool,
    agent: Uuid,
    event: &ReportedEvent,
    now: DateTime<Utc>,
) -> Result<Result<(), (ReportOutcome, String)>, AnalyticsError> {
    let (task, lease_epoch) = event.report.attempt();
    let attempt: Option<Attempt> = sqlx::query_as(
        "SELECT agent_id, claimed_at, ended_at FROM fact_attempt
         WHERE task_id = $1 AND lease_epoch = $2",
    )
    .bind(task.0)
    .bind(lease_epoch)
    .fetch_optional(pool)
    .await?;
    let retry = || {
        Err((
            ReportOutcome::Retry,
            "the claim of this attempt has not reached analytics yet".to_owned(),
        ))
    };
    let Some(attempt) = attempt else {
        return Ok(retry());
    };
    let (Some(holder), Some(claimed_at)) = (attempt.agent_id, attempt.claimed_at) else {
        return Ok(retry());
    };
    if holder != agent {
        return Ok(Err((
            ReportOutcome::Refused,
            "another agent holds this attempt".to_owned(),
        )));
    }
    let (started, ended) = event.report.window();
    let lease_end = attempt.ended_at.unwrap_or(now);
    if started < claimed_at - CLOCK_SKEW || ended > lease_end + CLOCK_SKEW {
        return Ok(Err((
            ReportOutcome::Refused,
            format!("it falls outside the lease, from {claimed_at} to {lease_end}"),
        )));
    }
    Ok(Ok(()))
}

/// The CloudEvent a report becomes, from `agent`, at the time it ended.
pub fn envelope(agent: Uuid, event: ReportedEvent) -> EventEnvelope {
    let (task, _) = event.report.attempt();
    let (_, ended) = event.report.window();
    let mut envelope = EventEnvelope::new(
        0,
        event.report.event_type(),
        "task",
        task.0,
        0,
        ended,
        event.report.data(),
    );
    envelope.id = event.id.to_string();
    envelope.source = format!("{AGENT_SOURCE_PREFIX}{agent}");
    debug_assert!(envelope.source.starts_with(MRN_PREFIX));
    envelope
}
