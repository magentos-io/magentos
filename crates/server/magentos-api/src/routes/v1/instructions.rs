//! Instructions: an organisation's blocks of the system prompt, what each is
//! assigned to, and the set a task's agent always receives
//! (docs/INSTRUCTIONS.md).
//!
//! Operators manage them, as they manage skills: a draft, a scan, an approval
//! of what they read. The agent holding a task's lease receives the approved
//! blocks, one per name, at the head of its prompt.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{StatusCode, header::CACHE_CONTROL},
    response::IntoResponse,
};
use magentos_contracts::{
    ApproveInstructionRequest, CreateInstructionRequest, InstructionAssignment, InstructionScope,
    ListInstructionAssignmentsResponse, OrganizationId, ScopeInstructionsQuery, SkillScanResponse,
    TaskId, TaskInstructionsQuery, UpdateInstructionRequest, ValidationError,
    validate_instruction_assignment, validate_instruction_body, validate_instruction_description,
    validate_instruction_name, validate_lease_epoch,
};
use magentos_domain::skills;
use uuid::Uuid;

use crate::{
    auth::{ActingUser, AgentCaller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// `GET /v1/organizations/{id}/instructions`.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.list_instructions(organization_id).await?))
}

/// `POST /v1/organizations/{id}/instructions`: a draft.
pub(crate) async fn create(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateInstructionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_instruction_name(&request.name).map_err(ApiError::validation)?;
    validate_instruction_description(&request.description).map_err(ApiError::validation)?;
    validate_instruction_body(&request.body).map_err(ApiError::validation)?;
    let instruction = state
        .store
        .create_instruction(organization_id, &request, actor, &idempotency_key)
        .await?;
    Ok((StatusCode::CREATED, Json(instruction)))
}

/// `GET /v1/instructions/{id}`.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_instruction(instruction_id).await?))
}

/// `PUT /v1/instructions/{id}`: a new body is a new version and a draft.
pub(crate) async fn update(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateInstructionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_instruction_description(&request.description).map_err(ApiError::validation)?;
    validate_instruction_body(&request.body).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .update_instruction(instruction_id, &request, actor, &idempotency_key)
            .await?,
    ))
}

/// `DELETE /v1/instructions/{id}`.
pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    state
        .store
        .delete_instruction(instruction_id, actor, &idempotency_key)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/instructions/{id}/scan`: what the scan of skills finds in it now.
pub(crate) async fn scan(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let instruction = state.store.get_instruction(instruction_id).await?;
    Ok(Json(SkillScanResponse {
        findings: skills::scan(&instruction.body),
    }))
}

/// `POST /v1/instructions/{id}/approve`: from now on tasks receive it. One the
/// scan blocks is refused, and so is one that changed since it was read.
pub(crate) async fn approve(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ApproveInstructionRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let instruction = state.store.get_instruction(instruction_id).await?;
    if skills::blocks_approval(&skills::scan(&instruction.body)) {
        return Err(ApiError::validation(ValidationError::InvalidInstruction(
            "the scan blocks this instruction; see GET /v1/instructions/{id}/scan".to_owned(),
        )));
    }
    Ok(Json(
        state
            .store
            .approve_instruction(
                instruction_id,
                &request.content_hash,
                actor,
                &idempotency_key,
            )
            .await?,
    ))
}

/// `GET /v1/instructions/{id}/assignments`.
pub(crate) async fn assignments(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListInstructionAssignmentsResponse {
        assignments: state
            .store
            .list_instruction_assignments(instruction_id)
            .await?,
    }))
}

/// `POST /v1/instructions/{id}/assignments`: assigns it, or locks or unlocks
/// it at the organisation.
pub(crate) async fn assign(
    State(state): State<AppState>,
    Path(instruction_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(assignment): ApiJson<InstructionAssignment>,
) -> Result<impl IntoResponse, ApiError> {
    validate_instruction_assignment(&assignment).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .assign_instruction(instruction_id, assignment, actor, &idempotency_key)
            .await?,
    ))
}

/// `DELETE /v1/instructions/{id}/assignments/{scope}/{scope_id}`.
pub(crate) async fn unassign(
    State(state): State<AppState>,
    Path((instruction_id, scope, scope_id)): Path<(Uuid, InstructionScope, Uuid)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .unassign_instruction(instruction_id, scope, scope_id, actor, &idempotency_key)
            .await?,
    ))
}

/// `GET /v1/instructions/effective?scope=&scope_id=`: what the tasks of a node
/// receive, and where each block comes from.
pub(crate) async fn effective(
    State(state): State<AppState>,
    Query(query): Query<ScopeInstructionsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .scope_instructions(query.scope, query.scope_id)
            .await?,
    ))
}

/// `GET /v1/tasks/{task_id}/instructions?lease_epoch=`: the approved blocks the
/// agent holding the task's lease receives, with their text. Never cached.
pub(crate) async fn task_instructions(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    Query(query): Query<TaskInstructionsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(query.lease_epoch).map_err(ApiError::validation)?;
    Ok((
        [(CACHE_CONTROL, "no-store")],
        Json(
            state
                .store
                .task_instructions(task_id, agent, query.lease_epoch)
                .await?,
        ),
    ))
}
