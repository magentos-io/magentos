//! Skills: an organisation's catalogue of `SKILL.md` instructions, what each
//! is assigned to, and the set a task's agent receives (docs/SKILLS.md).
//!
//! Operators manage them. A skill starts as a draft, written by hand or read
//! from a Git repository, and an operator approves what the scan and their
//! own reading allow; the agent holding a task's lease receives approved
//! skills only.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{StatusCode, header::CACHE_CONTROL},
    response::IntoResponse,
};
use magentos_contracts::{
    CreateSkillRequest, ImportSkillRequest, ListSkillAssignmentsResponse, OrganizationId,
    SkillAssignment, SkillScanResponse, SkillScope, SkillSource, TaskId, TaskSkillsQuery,
    UpdateSkillRequest, ValidationError, validate_lease_epoch, validate_skill_body,
    validate_skill_name,
};
use magentos_domain::skills;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{ActingUser, AgentCaller},
    error::ApiError,
    idempotency::IdempotencyKey,
    json::ApiJson,
    state::AppState,
};

/// The most a skill read from a host may weigh.
const MAX_IMPORT_BYTES: u64 = 64 * 1024;

/// `GET /v1/organizations/{id}/skills`.
pub(crate) async fn list(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.list_skills(organization_id).await?))
}

/// `POST /v1/organizations/{id}/skills`: a draft.
pub(crate) async fn create(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<CreateSkillRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_skill_name(&request.name).map_err(ApiError::validation)?;
    validate_skill_body(&request.body).map_err(ApiError::validation)?;
    let skill = state
        .store
        .create_skill(
            organization_id,
            &request.name,
            &request.body,
            None,
            actor,
            &idempotency_key,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(skill)))
}

/// `POST /v1/organizations/{id}/skills/import`: reads `SKILL.md` from a
/// repository, at the commit the branch points to now, into a draft that
/// remembers where it came from.
///
/// Whatever the repository holds is untrusted text that an agent would read,
/// so the import assigns nothing and approves nothing.
pub(crate) async fn import(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ImportSkillRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let path = request.path.trim_matches('/').to_owned();
    if request.repository.split('/').count() != 2
        || request
            .path
            .split('/')
            .any(|part| part == ".." || part == ".")
    {
        return Err(ApiError::validation(
            "repository is `owner/name`, and path stays inside it",
        ));
    }
    let name = request
        .name
        .clone()
        .or_else(|| {
            path.rsplit('/')
                .next()
                .filter(|last| !last.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| request.repository.rsplit('/').next().map(str::to_owned))
        .unwrap_or_default();
    validate_skill_name(&name).map_err(ApiError::validation)?;

    let host = state.git_host_connection(request.connection_id).await?;
    let branch = request.git_ref.as_deref().unwrap_or("main");
    let commit = host
        .adapter
        .branch_head(&host.context, &request.repository, branch)
        .await?;
    let file = if path.is_empty() {
        "SKILL.md".to_owned()
    } else {
        format!("{path}/SKILL.md")
    };
    let content = host
        .adapter
        .read_file(
            &host.context,
            &request.repository,
            &commit,
            &file,
            MAX_IMPORT_BYTES,
        )
        .await?;
    let body = content.content.ok_or_else(|| {
        ApiError::validation(format!(
            "{file} could not be read as text of at most {MAX_IMPORT_BYTES} bytes"
        ))
    })?;
    let source = SkillSource {
        repository: request.repository.clone(),
        path: path.clone(),
        commit_sha: commit.clone(),
        // Only the host we know the web address of; empty otherwise.
        url: if host.adapter.kind() == "github" {
            format!(
                "https://github.com/{}/tree/{commit}/{path}",
                request.repository
            )
            .trim_end_matches('/')
            .to_owned()
        } else {
            String::new()
        },
    };
    let skill = state
        .store
        .create_skill(
            organization_id,
            &name,
            &body,
            Some(source),
            actor,
            &idempotency_key,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(skill)))
}

/// `GET /v1/skills/{id}`.
pub(crate) async fn get(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.store.get_skill(skill_id).await?))
}

/// `PUT /v1/skills/{id}`: a new body, which is a new version and a draft.
pub(crate) async fn update(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<UpdateSkillRequest>,
) -> Result<impl IntoResponse, ApiError> {
    validate_skill_body(&request.body).map_err(ApiError::validation)?;
    Ok(Json(
        state
            .store
            .update_skill(skill_id, &request.body, actor, &idempotency_key)
            .await?,
    ))
}

/// `DELETE /v1/skills/{id}`.
pub(crate) async fn delete(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    state
        .store
        .delete_skill(skill_id, actor, &idempotency_key)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/skills/{id}/scan`: what the scan finds in the skill now.
pub(crate) async fn scan(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let skill = state.store.get_skill(skill_id).await?;
    Ok(Json(SkillScanResponse {
        findings: skills::scan(&skill.body),
    }))
}

/// Body of `POST /v1/skills/{id}/approve`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApproveRequest {
    /// The hash of the body the operator read.
    content_hash: String,
}

/// `POST /v1/skills/{id}/approve`: from now on agents receive it. A skill the
/// scan blocks is refused, and so is one that changed since it was read.
pub(crate) async fn approve(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(request): ApiJson<ApproveRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let skill = state.store.get_skill(skill_id).await?;
    let findings = skills::scan(&skill.body);
    if skills::blocks_approval(&findings) {
        return Err(ApiError::validation(ValidationError::InvalidSkill(
            "the scan blocks this skill; see GET /v1/skills/{id}/scan".to_owned(),
        )));
    }
    Ok(Json(
        state
            .store
            .approve_skill(skill_id, &request.content_hash, actor, &idempotency_key)
            .await?,
    ))
}

/// `GET /v1/skills/{id}/assignments`.
pub(crate) async fn assignments(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(ListSkillAssignmentsResponse {
        assignments: state.store.list_skill_assignments(skill_id).await?,
    }))
}

/// `POST /v1/skills/{id}/assignments`.
pub(crate) async fn assign(
    State(state): State<AppState>,
    Path(skill_id): Path<Uuid>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    ApiJson(assignment): ApiJson<SkillAssignment>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .assign_skill(skill_id, assignment, actor, &idempotency_key)
            .await?,
    ))
}

/// `DELETE /v1/skills/{id}/assignments/{scope}/{scope_id}`.
pub(crate) async fn unassign(
    State(state): State<AppState>,
    Path((skill_id, scope, scope_id)): Path<(Uuid, SkillScope, Uuid)>,
    ActingUser(actor): ActingUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state
            .store
            .unassign_skill(
                skill_id,
                SkillAssignment { scope, scope_id },
                actor,
                &idempotency_key,
            )
            .await?,
    ))
}

/// `GET /v1/tasks/{task_id}/skills?lease_epoch=`: the approved skills the
/// agent holding the task's lease receives, with their text. Never cached.
pub(crate) async fn task_skills(
    State(state): State<AppState>,
    Path(task_id): Path<TaskId>,
    AgentCaller(agent): AgentCaller,
    Query(query): Query<TaskSkillsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    validate_lease_epoch(query.lease_epoch).map_err(ApiError::validation)?;
    Ok((
        [(CACHE_CONTROL, "no-store")],
        Json(
            state
                .store
                .task_skills(task_id, agent, query.lease_epoch)
                .await?,
        ),
    ))
}
