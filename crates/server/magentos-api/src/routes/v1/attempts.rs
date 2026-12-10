//! Watching attempts: their output and what they are doing.
//!
//! The operator and administrators watch everything; another user only the
//! projects they own. Agents watch nothing.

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
    AttemptActivityList, AttemptMessageList, AttemptOutputQuery, LIVE_ATTEMPT_SECONDS,
    MAX_OUTPUT_PAGE, Principal, SendMessageRequest, TaskId, UserId, validate_attempt_output_query,
    validate_send_message,
};

use crate::{
    auth::{ActingUser, Caller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

const LAST_EVENT_ID: &str = "last-event-id";
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// Whose projects `principal` is limited to; `None` is every project.
fn limited_to(principal: Principal) -> Result<Option<UserId>, ApiError> {
    match principal {
        _ if principal.administers() => Ok(None),
        Principal::User(user) => Ok(Some(user.user_id)),
        _ => Err(ApiError::Forbidden("only people watch attempts".into())),
    }
}

pub(crate) async fn may_watch(
    state: &AppState,
    principal: Principal,
    task: TaskId,
) -> Result<(), ApiError> {
    match limited_to(principal)? {
        Some(user) if !state.store.owns_task_project(user, task).await? => Err(
            ApiError::Forbidden("only the project's owner or an administrator watches it".into()),
        ),
        _ => Ok(()),
    }
}

/// `GET /v1/tasks/{task_id}/output`: a page of an attempt's output, of the
/// latest attempt unless `epoch` names one.
pub(crate) async fn output(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(principal): Caller,
    query: Result<Query<AttemptOutputQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_attempt_output_query(&query).map_err(ApiError::validation)?;
    may_watch(&state, principal, task_id).await?;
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
    Caller(principal): Caller,
    headers: HeaderMap,
    query: Result<Query<AttemptOutputQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Query(query) = query.map_err(ApiError::validation)?;
    validate_attempt_output_query(&query).map_err(ApiError::validation)?;
    may_watch(&state, principal, task_id).await?;
    let resume = headers
        .get(LAST_EVENT_ID)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(':'))
        .and_then(|(epoch, line)| Some((epoch.parse().ok()?, line.parse().ok()?)));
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
        .output(task_id, epoch, after, query.epoch.is_some());
    Ok((
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    ))
}

/// `GET /v1/attempts`: what the live attempts are doing.
pub(crate) async fn list(
    State(state): State<AppState>,
    Caller(principal): Caller,
) -> Result<impl IntoResponse, ApiError> {
    let attempts = state
        .store
        .list_live_attempts(
            limited_to(principal)?,
            Duration::from_secs(LIVE_ATTEMPT_SECONDS),
        )
        .await?;
    Ok(Json(AttemptActivityList { attempts }))
}

/// `GET /v1/attempts/stream`: the same list, again whenever it changes.
pub(crate) async fn stream(
    State(state): State<AppState>,
    Caller(principal): Caller,
) -> Result<impl IntoResponse, ApiError> {
    let events = state.attempt_feed.activity(limited_to(principal)?);
    Ok((
        [("x-accel-buffering", "no")],
        Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE_INTERVAL)),
    ))
}

/// `GET /v1/tasks/{task_id}/messages`: what was sent to its attempts.
pub(crate) async fn messages(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(principal): Caller,
) -> Result<impl IntoResponse, ApiError> {
    may_watch(&state, principal, task_id).await?;
    Ok(Json(AttemptMessageList {
        messages: state.store.list_attempt_messages(task_id).await?,
    }))
}

/// `POST /v1/tasks/{task_id}/messages`: tells the agent working on it
/// something. Whoever may watch it may.
pub(crate) async fn send_message(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    Caller(principal): Caller,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<SendMessageRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_send_message(&request).map_err(ApiError::validation)?;
    may_watch(&state, principal, task_id).await?;
    let message = state
        .store
        .send_attempt_message(task_id, request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(message)))
}
