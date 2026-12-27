//! Watching attempts: their output and what they are doing.
//!
//! Whoever holds `io.magentos.attempt.watch` on a task's project watches it,
//! and `io.magentos.attempt.steer` tells its agent something; when someone
//! owns the agent at work, only they do, unless a role grants the `*_any`
//! permissions there (`docs/AUTHORIZATION.md`). Agents watch nothing.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, Query, State, rejection::QueryRejection},
    http::{HeaderMap, StatusCode},
    response::{
        IntoResponse,
        sse::{KeepAlive, Sse},
    },
};
use magentos_contracts::{
    AttemptActivityList, AttemptMessageList, AttemptOutputQuery, ControlRequest,
    LIVE_ATTEMPT_SECONDS, MAX_OUTPUT_PAGE, SendMessageRequest, TaskId, capability,
    validate_attempt_output_query, validate_send_message,
};

use crate::{
    auth::{ActingUser, CallerGrants},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

const LAST_EVENT_ID: &str = "last-event-id";
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// Refuses unless the caller may do `permission` on the work on `task`: on
/// its attempt `epoch`, or on its latest attempt.
pub(crate) async fn require_on_attempt(
    state: &AppState,
    grants: &CallerGrants,
    permission: &str,
    task: TaskId,
    epoch: Option<i64>,
) -> Result<(), ApiError> {
    let location = state.store.attempt_location(task, epoch).await?;
    grants.require(permission, location)
}

/// Refuses unless the caller may do `permission` on the work on `task`, as
/// its latest attempt stands.
pub(crate) async fn require_on_task(
    state: &AppState,
    grants: &CallerGrants,
    permission: &str,
    task: TaskId,
) -> Result<(), ApiError> {
    require_on_attempt(state, grants, permission, task, None).await
}

/// `GET /v1/tasks/{task_id}/output`: a page of an attempt's output, of the
/// latest attempt unless `epoch` names one.
pub(crate) async fn output(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    grants: CallerGrants,
    query: Result<Query<AttemptOutputQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_attempt_output_query(&query).map_err(ApiError::validation)?;
    require_on_attempt(
        &state,
        &grants,
        capability::ATTEMPT_WATCH,
        task_id,
        query.epoch,
    )
    .await?;
    let epoch = match query.epoch {
        Some(epoch) => epoch,
        None => state
            .store
            .latest_attempt_epoch(task_id)
            .await?
            .unwrap_or(0),
    };
    Ok(Json(
        state
            .store
            .list_attempt_output(
                task_id,
                epoch,
                query.after.unwrap_or(0),
                query.limit.unwrap_or(MAX_OUTPUT_PAGE),
            )
            .await?,
    ))
}

/// `GET /v1/tasks/{task_id}/output/stream`: the same output as server-sent
/// events, then every later line. Event IDs are `<epoch>:<line>`.
pub(crate) async fn output_stream(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    grants: CallerGrants,
    headers: HeaderMap,
    query: Result<Query<AttemptOutputQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_attempt_output_query(&query).map_err(ApiError::validation)?;
    let resume: Option<(i64, i64)> = headers
        .get(LAST_EVENT_ID)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(':'))
        .and_then(|(epoch, line)| Some((epoch.parse().ok()?, line.parse().ok()?)));
    // Authorize the attempt that is streamed: a resumed one, not the one the
    // query names, so `Last-Event-ID` cannot reach another agent's output.
    let authorized = resume.map(|(epoch, _)| epoch).or(query.epoch);
    require_on_attempt(
        &state,
        &grants,
        capability::ATTEMPT_WATCH,
        task_id,
        authorized,
    )
    .await?;
    let (epoch, after) = match resume {
        Some(resume) => resume,
        None => {
            let epoch = match query.epoch {
                Some(epoch) => epoch,
                None => state
                    .store
                    .latest_attempt_epoch(task_id)
                    .await?
                    .unwrap_or(0),
            };
            (epoch, query.after.unwrap_or(0))
        }
    };
    let events = state
        .attempt_feed
        .output(task_id, epoch, after, query.epoch.is_some(), grants.0);
    Ok((
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    ))
}

/// `GET /v1/attempts`: what the live attempts are doing: those of agents no
/// one owns where the caller watches attempts, of their own agents, and of
/// other people's where they hold `io.magentos.agent.read_any`.
pub(crate) async fn list(
    State(state): State<AppState>,
    CallerGrants(grants): CallerGrants,
) -> Result<impl IntoResponse, ApiError> {
    let attempts = state
        .store
        .list_live_attempts(
            &grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY),
            Duration::from_secs(LIVE_ATTEMPT_SECONDS),
        )
        .await?;
    Ok(Json(AttemptActivityList { attempts }))
}

/// `GET /v1/attempts/stream`: the same list, again whenever it changes.
pub(crate) async fn stream(
    State(state): State<AppState>,
    CallerGrants(grants): CallerGrants,
) -> Result<impl IntoResponse, ApiError> {
    let events = state
        .attempt_feed
        .activity(grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY));
    Ok((
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    ))
}

/// `GET /v1/tasks/{task_id}/messages`: what was sent to its attempts.
pub(crate) async fn messages(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    grants: CallerGrants,
) -> Result<impl IntoResponse, ApiError> {
    require_on_task(&state, &grants, capability::ATTEMPT_WATCH, task_id).await?;
    // Each message belongs to an attempt, whose agent may be someone's
    // private one: keep only the attempts the caller may watch.
    let mut messages = state.store.list_attempt_messages(task_id).await?;
    let mut watchable = std::collections::HashMap::new();
    for message in &messages {
        if let std::collections::hash_map::Entry::Vacant(entry) =
            watchable.entry(message.lease_epoch)
        {
            let location = state
                .store
                .attempt_location(task_id, Some(message.lease_epoch))
                .await?;
            entry.insert(grants.require(capability::ATTEMPT_WATCH, location).is_ok());
        }
    }
    messages.retain(|message| watchable[&message.lease_epoch]);
    Ok(Json(AttemptMessageList { messages }))
}

/// `POST /v1/tasks/{task_id}/control`: pauses, resumes, approves a gate of,
/// or edits the loop of the attempt a lease epoch names.
pub(crate) async fn control(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    grants: CallerGrants,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ControlRequest>,
) -> Result<impl IntoResponse, ApiError> {
    require_on_task(&state, &grants, capability::ATTEMPT_STEER, task_id).await?;
    let control = state
        .store
        .control_attempt(task_id, request, actor, &idempotency_key)
        .await?;
    Ok(Json(control))
}

/// `POST /v1/tasks/{task_id}/messages`: tells the agent working on it
/// something.
pub(crate) async fn send_message(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    grants: CallerGrants,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SendMessageRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_send_message(&request).map_err(ApiError::validation)?;
    require_on_task(&state, &grants, capability::ATTEMPT_STEER, task_id).await?;
    let message = state
        .store
        .send_attempt_message(task_id, request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(message)))
}
