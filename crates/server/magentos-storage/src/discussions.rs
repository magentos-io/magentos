//! Discussions: the tickets an agent proposes from a talk with a person, and
//! the work task a person creates by accepting one.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AcceptProposalRequest, AgentId, AgentPrincipal, CreateTaskRequest, ProjectId, ProposalId,
    ProposalStatus, ProposeTicketRequest, RepositoryId, TaskId, TaskKind, TaskResponse,
    TicketProposal, TicketProposalList, TicketSpec, UserId, validate_accept_proposal,
    validate_propose_ticket,
};
use magentos_domain::TaskStatus;
use serde_json::Value;
use sqlx::{FromRow, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    command::{Audited, Executed, NewEvent, request_hash},
    current_lease, database_now, ensure_task_in_project, insert_task, verify_lease_holder,
};

const PROPOSE_SCOPE: &str = "tasks.propose_ticket";
const ACCEPT_SCOPE: &str = "tasks.accept_proposal";
const PROPOSAL_COLUMNS: &str = "id, task_id, agent_id, spec, status, created_at, decided_at, \
                                decided_by, created_task_id";

#[derive(FromRow)]
struct ProposalRow {
    id: Uuid,
    task_id: Uuid,
    agent_id: Uuid,
    spec: Value,
    status: String,
    created_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
    decided_by: Option<Uuid>,
    created_task_id: Option<Uuid>,
}

impl TryFrom<ProposalRow> for TicketProposal {
    type Error = StorageError;

    fn try_from(row: ProposalRow) -> Result<Self, Self::Error> {
        let spec: TicketSpec = serde_json::from_value(row.spec)
            .map_err(|error| StorageError::InvalidTaskState(format!("stored ticket: {error}")))?;
        let status = ProposalStatus::parse(&row.status).ok_or_else(|| {
            StorageError::InvalidTaskState(format!("stored proposal status {}", row.status))
        })?;
        Ok(Self {
            id: ProposalId(row.id),
            task_id: TaskId(row.task_id),
            agent_id: AgentId(row.agent_id),
            spec,
            status,
            created_at: row.created_at,
            decided_at: row.decided_at,
            decided_by: row.decided_by.map(UserId),
            created_task_id: row.created_task_id.map(TaskId),
        })
    }
}

/// What a discussion holds that an accepted ticket inherits.
struct Discussion {
    repository_id: Uuid,
    status: TaskStatus,
}

/// Locks `task_id` and checks that it is a discussion.
async fn lock_discussion(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: TaskId,
) -> Result<Discussion, StorageError> {
    let row = sqlx::query("SELECT repository_id, status, kind FROM tasks WHERE id = $1 FOR UPDATE")
        .bind(task_id.0)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(StorageError::TaskNotFound)?;
    if row.get::<String, _>("kind") != TaskKind::Discussion.as_str() {
        return Err(StorageError::NotADiscussion);
    }
    let status = TaskStatus::parse(&row.get::<String, _>("status"))
        .map_err(|error| StorageError::InvalidTaskState(error.to_string()))?;
    Ok(Discussion {
        repository_id: row.get("repository_id"),
        status,
    })
}

impl Store {
    /// Records the ticket the agent holding a discussion's lease proposes; the
    /// proposal still pending, if any, is superseded.
    pub async fn propose_ticket(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: ProposeTicketRequest,
        idempotency_key: &str,
    ) -> Result<TicketProposal, StorageError> {
        validate_propose_ticket(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(PROPOSE_SCOPE, &(task_id, agent.agent_id, &request))?;
        self.run_command(
            PROPOSE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                ensure_task_in_project(transaction, task_id, agent.project_id).await?;
                let discussion = lock_discussion(transaction, task_id).await?;
                let lease = current_lease(transaction, task_id).await?;
                let lease = verify_lease_holder(lease, agent.agent_id.0, request.lease_epoch)?;
                if lease.expires_at <= database_now(transaction).await? {
                    return Err(StorageError::LeaseExpired);
                }
                if !discussion.status.can_release() {
                    return Err(StorageError::LeaseNotHeld);
                }
                sqlx::query(
                    "UPDATE ticket_proposals SET status = 'superseded', decided_at = now()
                     WHERE task_id = $1 AND status = 'pending'",
                )
                .bind(task_id.0)
                .execute(&mut **transaction)
                .await?;
                let spec = serde_json::to_value(&request.spec)
                    .map_err(|error| StorageError::InvalidTaskState(error.to_string()))?;
                let row: ProposalRow = sqlx::query_as(&format!(
                    "INSERT INTO ticket_proposals (id, task_id, agent_id, lease_epoch, spec)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING {PROPOSAL_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(task_id.0)
                .bind(agent.agent_id.0)
                .bind(lease.epoch)
                .bind(spec)
                .fetch_one(&mut **transaction)
                .await?;
                let response = TicketProposal::try_from(row)?;
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    "io.magentos.task.ticket_proposed.v1",
                    &response,
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// A discussion's proposals, oldest first. With a `project` scope, a
    /// discussion of another project is reported as not found.
    pub async fn list_ticket_proposals(
        &self,
        task_id: TaskId,
        project: Option<ProjectId>,
    ) -> Result<TicketProposalList, StorageError> {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT task.kind FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             WHERE task.id = $1 AND ($2::uuid IS NULL OR repository.project_id = $2)",
        )
        .bind(task_id.0)
        .bind(project.map(|id| id.0))
        .fetch_optional(&self.pool)
        .await?;
        if found.is_none() {
            return Err(StorageError::TaskNotFound);
        }
        let rows: Vec<ProposalRow> = sqlx::query_as(&format!(
            "SELECT {PROPOSAL_COLUMNS} FROM ticket_proposals
             WHERE task_id = $1 ORDER BY created_at, id"
        ))
        .bind(task_id.0)
        .fetch_all(&self.pool)
        .await?;
        Ok(TicketProposalList {
            proposals: rows
                .into_iter()
                .map(TicketProposal::try_from)
                .collect::<Result<_, _>>()?,
        })
    }

    /// Turns a pending proposal into a ready work task, as the person edited
    /// it, and closes the discussion: its lease ends and it completes. The
    /// response is the new task.
    pub async fn accept_ticket_proposal(
        &self,
        task_id: TaskId,
        proposal_id: ProposalId,
        request: AcceptProposalRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        validate_accept_proposal(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(ACCEPT_SCOPE, &(task_id, proposal_id, &request))?;
        // What the new task names is checked before the transaction, as a
        // created task's is; the transaction checks the proposal again.
        let row: Option<(Uuid, String, Value)> = sqlx::query_as(
            "SELECT task.repository_id, task.base_sha, proposal.spec
             FROM ticket_proposals proposal JOIN tasks task ON task.id = proposal.task_id
             WHERE proposal.id = $1 AND proposal.task_id = $2",
        )
        .bind(proposal_id.0)
        .bind(task_id.0)
        .fetch_optional(&self.pool)
        .await?;
        let (repository_id, base_sha, proposed) = row.ok_or(StorageError::ProposalNotFound)?;
        let proposed: TicketSpec = serde_json::from_value(proposed)
            .map_err(|error| StorageError::InvalidTaskState(format!("stored ticket: {error}")))?;
        let spec = request.spec.clone().unwrap_or(proposed);
        let create = CreateTaskRequest {
            parent_task_id: None,
            repository_id: RepositoryId(repository_id),
            title: spec.title.trim().to_owned(),
            base_sha: request.base_sha.clone().unwrap_or(base_sha),
            description: Some(spec.description()),
            priority: request.priority,
            external_link: request.external_link.clone(),
            assigned_agent_id: request.assigned_agent_id,
            kind: Some(TaskKind::Work),
            environment: None,
        };
        magentos_contracts::validate_create_task(&create).map_err(StorageError::InvalidRequest)?;
        self.check_new_task(&create).await?;
        self.run_command(
            ACCEPT_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let discussion = lock_discussion(transaction, task_id).await?;
                if discussion.repository_id != create.repository_id.0 {
                    return Err(StorageError::ProposalNotFound);
                }
                let pending: Option<String> = sqlx::query_scalar(
                    "SELECT status FROM ticket_proposals
                     WHERE id = $1 AND task_id = $2 FOR UPDATE",
                )
                .bind(proposal_id.0)
                .bind(task_id.0)
                .fetch_optional(&mut **transaction)
                .await?;
                match pending.as_deref() {
                    None => return Err(StorageError::ProposalNotFound),
                    Some("pending") => {}
                    Some(_) => return Err(StorageError::ProposalNotPending),
                }
                let (task, created) = insert_task(transaction, create).await?;
                sqlx::query(
                    "UPDATE ticket_proposals
                     SET status = 'accepted', decided_at = now(), decided_by = $2,
                         created_task_id = $3
                     WHERE id = $1",
                )
                .bind(proposal_id.0)
                .bind(actor.map(|user| user.0))
                .bind(task.id.0)
                .execute(&mut **transaction)
                .await?;
                let now = database_now(transaction).await?;
                sqlx::query(
                    "UPDATE leases SET expires_at = LEAST(expires_at, $3),
                         ended_at = COALESCE(ended_at, $3),
                         ending = COALESCE(ending, 'released')
                     WHERE resource_type = $1 AND resource_id = $2",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .bind(now)
                .execute(&mut **transaction)
                .await?;
                // A discussion that closed before the person read its last
                // proposal completes all the same: it led to a ticket.
                sqlx::query("UPDATE tasks SET status = $2, version = version + 1 WHERE id = $1")
                    .bind(task_id.0)
                    .bind(TaskStatus::Completed.as_str())
                    .execute(&mut **transaction)
                    .await?;
                let closed = NewEvent::new(
                    "task",
                    task_id.0,
                    "io.magentos.task.ticket_accepted.v1",
                    &Audited::new(
                        actor,
                        &serde_json::json!({
                            "task_id": task_id,
                            "proposal_id": proposal_id,
                            "created_task_id": task.id,
                        }),
                    ),
                )?;
                Ok(Executed {
                    response: task,
                    events: vec![created, closed],
                })
            },
        )
        .await
    }
}
