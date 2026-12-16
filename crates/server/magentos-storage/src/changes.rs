//! Changes that agents propose for the tasks they lease.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AgentId, AgentPrincipal, ChangeId, ChangeResponse, ConnectionId, ProjectId,
    ProposeChangeRequest, RepositoryId, TASK_CHANGE_PROPOSED, TaskChangeProposed, TaskId,
    normalize_result_sha, validate_change_advances_base, validate_propose_change,
    validate_proposed_branch,
};
use magentos_domain::{ChangeStatus, TaskStatus};
use sqlx::FromRow;
use url::Url;
use uuid::Uuid;

use crate::{
    LeaseRow, StorageError, Store,
    command::{Executed, NewEvent, request_hash},
    current_lease, database_now, ensure_task_in_project, lock_task,
    outbox::OutboxDestination,
    verify_lease_holder,
};

const CHANGE_PROPOSE_SCOPE: &str = "changes.propose";
/// Names of the constraints a proposal can violate, from migration `0013`.
const RESULT_UNIQUE_CONSTRAINT: &str = "changes_task_id_result_sha_key";
const ONE_OPEN_CONSTRAINT: &str = "changes_one_open_per_task_idx";
const DEFAULT_CHANGE_LIST_LIMIT: u32 = 50;
const MAX_CHANGE_LIST_LIMIT: u32 = 200;
pub(crate) const CHANGE_COLUMNS: &str = "id, task_id, proposed_by, lease_epoch, agent_harness, \
                              agent_model, base_sha, result_sha, branch, status, version, \
                              created_at";

/// Filters for [`Store::query_changes`].
#[derive(Debug, Default)]
pub struct ChangeFilter {
    /// Restrict to one task.
    pub task_id: Option<TaskId>,
    /// Restrict to the tasks of one project.
    pub project_id: Option<ProjectId>,
    /// Restrict to the tasks of one repository.
    pub repository_id: Option<RepositoryId>,
    /// Restrict to one lifecycle state.
    pub status: Option<ChangeStatus>,
    /// Maximum number of changes to return.
    pub limit: Option<u32>,
}

/// What a caller needs to check a proposed change against its Git host.
#[derive(Debug)]
pub struct ChangeProposalTarget {
    /// The task's immutable baseline.
    pub base_sha: String,
    /// Remote of the task's repository.
    pub git_remote_url: Url,
    /// Ref the repository integrates into, such as `refs/heads/main`.
    pub default_ref: String,
    /// Connection that reaches the repository, if it has one.
    pub connection_id: Option<ConnectionId>,
}

impl Store {
    /// Checks, without locking or writing anything, that `request` could
    /// currently be proposed, and returns what is needed to verify it with Git.
    ///
    /// This lets a caller refuse an agent that does not hold a valid lease
    /// before spending a call to the Git host on it, and keeps the host from
    /// being used to read branches on behalf of anyone else. The answer is a
    /// snapshot: [`propose_change`](Self::propose_change) repeats every check
    /// inside its transaction and remains the authority.
    pub async fn prepare_change_proposal(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: &ProposeChangeRequest,
    ) -> Result<ChangeProposalTarget, StorageError> {
        validate_propose_change(request).map_err(StorageError::InvalidChange)?;
        validate_proposed_branch(task_id, request).map_err(StorageError::InvalidChange)?;

        let snapshot = self.lease_snapshot(task_id, agent.project_id).await?;
        ensure_can_propose(
            snapshot.status,
            snapshot.lease,
            snapshot.now,
            agent.agent_id,
            request,
        )?;
        validate_change_advances_base(&snapshot.base_sha, &request.result_sha)
            .map_err(StorageError::InvalidChange)?;

        Ok(ChangeProposalTarget {
            base_sha: snapshot.base_sha,
            git_remote_url: snapshot.git_remote_url,
            default_ref: snapshot.default_ref,
            connection_id: snapshot.connection_id,
        })
    }

    /// Checks, without locking or writing anything, that `agent` holds lease
    /// `lease_epoch` of a task of `repository_id`, and returns what the Git
    /// proxy needs to accept a push to that lease's branch.
    ///
    /// Like [`prepare_change_proposal`](Self::prepare_change_proposal), the
    /// answer is a snapshot taken before any Git command runs: the lease can
    /// still expire during the push, and the proposal checks it again.
    pub async fn prepare_push(
        &self,
        repository_id: RepositoryId,
        task_id: TaskId,
        agent: AgentPrincipal,
        lease_epoch: i64,
    ) -> Result<PushTarget, StorageError> {
        let snapshot = self.lease_snapshot(task_id, agent.project_id).await?;
        if snapshot.repository_id != repository_id {
            return Err(StorageError::TaskNotFound);
        }
        ensure_lease_usable(
            snapshot.status,
            snapshot.lease,
            snapshot.now,
            agent.agent_id,
            lease_epoch,
        )?;

        Ok(PushTarget {
            base_sha: snapshot.base_sha,
            git_remote_url: snapshot.git_remote_url,
            connection_id: snapshot.connection_id,
        })
    }

    /// Reads a task of `project_id` with its repository and lease, without
    /// locking anything.
    async fn lease_snapshot(
        &self,
        task_id: TaskId,
        project_id: ProjectId,
    ) -> Result<LeaseSnapshot, StorageError> {
        let row = sqlx::query_as::<_, ProposalRow>(
            "SELECT task.status, task.base_sha, task.repository_id,
                    repository.git_remote_url, repository.default_ref, repository.connection_id,
                    lease.holder_id AS lease_holder_id,
                    lease.epoch AS lease_epoch,
                    lease.expires_at AS lease_expires_at,
                    lease.holder_harness AS lease_holder_harness,
                    lease.holder_model AS lease_holder_model,
                    now() AS now
             FROM tasks task
             JOIN repositories repository ON repository.id = task.repository_id
             LEFT JOIN leases lease
                    ON lease.resource_type = 'task' AND lease.resource_id = task.id
             WHERE task.id = $1 AND repository.project_id = $2
               -- A discussion is worked read-only: nothing to push or propose.
               AND task.kind = 'work'",
        )
        .bind(task_id.0)
        .bind(project_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::TaskNotFound)?;

        let status = TaskStatus::parse(&row.status)
            .map_err(|error| StorageError::InvalidTaskState(error.to_string()))?;
        let lease = match (row.lease_holder_id, row.lease_epoch, row.lease_expires_at) {
            (Some(holder_id), Some(epoch), Some(expires_at)) => Some(LeaseRow {
                holder_id,
                epoch,
                expires_at,
                holder_harness: row.lease_holder_harness,
                holder_model: row.lease_holder_model,
            }),
            _ => None,
        };
        Ok(LeaseSnapshot {
            status,
            lease,
            now: row.now,
            base_sha: row.base_sha,
            repository_id: RepositoryId(row.repository_id),
            git_remote_url: row.git_remote_url.parse()?,
            default_ref: row.default_ref,
            connection_id: row.connection_id.map(ConnectionId),
        })
    }

    /// Returns the change an earlier call proposed under this key, if any.
    ///
    /// For a caller that verifies the branch before proposing: a repeat of a
    /// request that already succeeded must return its original outcome, not
    /// re-verify a branch that may have moved since. A key reused with another
    /// request is rejected.
    pub async fn replay_proposed_change(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: &ProposeChangeRequest,
        idempotency_key: &str,
    ) -> Result<Option<ChangeResponse>, StorageError> {
        let hash = request_hash(CHANGE_PROPOSE_SCOPE, &(task_id, agent.agent_id, request))?;
        self.stored_response(CHANGE_PROPOSE_SCOPE, idempotency_key, &hash)
            .await
    }

    /// Publishes the result of a leased task as a change and moves the task to
    /// `change_proposed`.
    ///
    /// The caller must hold the task's lease at the epoch it presents, and the
    /// lease must still be valid in PostgreSQL time. The change copies the
    /// task's `base_sha`, so a result can never be recorded against another
    /// baseline. A task has at most one open change, and a result commit can be
    /// proposed only once per task. Repeating the same task, request, and
    /// idempotency key returns the original change.
    ///
    /// Storage does not check the commit against Git: callers verify that the
    /// branch carries the result before proposing, outside any transaction.
    pub async fn propose_change(
        &self,
        task_id: TaskId,
        agent: AgentPrincipal,
        request: ProposeChangeRequest,
        idempotency_key: &str,
    ) -> Result<ChangeResponse, StorageError> {
        validate_propose_change(&request).map_err(StorageError::InvalidChange)?;
        validate_proposed_branch(task_id, &request).map_err(StorageError::InvalidChange)?;
        let result_sha =
            normalize_result_sha(&request.result_sha).map_err(StorageError::InvalidChange)?;

        let hash = request_hash(CHANGE_PROPOSE_SCOPE, &(task_id, agent.agent_id, &request))?;
        self.run_command(
            CHANGE_PROPOSE_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                ensure_task_in_project(transaction, task_id, agent.project_id).await?;
                let task = lock_task(transaction, task_id).await?;
                if task.discussion {
                    return Err(StorageError::DiscussionTakesNoChange);
                }
                let now = database_now(transaction).await?;
                let lease = current_lease(transaction, task_id).await?;
                let lease = ensure_can_propose(task.status, lease, now, agent.agent_id, &request)?;
                validate_change_advances_base(&task.base_sha, &result_sha)
                    .map_err(StorageError::InvalidChange)?;

                let row = sqlx::query_as::<_, ChangeRow>(&format!(
                    "INSERT INTO changes
                        (id, task_id, proposed_by, lease_epoch, agent_harness, agent_model,
                         base_sha, result_sha, branch, status)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                     RETURNING {CHANGE_COLUMNS}"
                ))
                .bind(Uuid::new_v4())
                .bind(task_id.0)
                .bind(agent.agent_id.0)
                .bind(lease.epoch)
                // Copied from the lease: the profile the agent had at claim.
                .bind(&lease.holder_harness)
                .bind(&lease.holder_model)
                .bind(&task.base_sha)
                .bind(&result_sha)
                .bind(&request.branch)
                .bind(ChangeStatus::Proposed.as_str())
                .fetch_one(&mut **transaction)
                .await
                .map_err(|error| match error {
                    sqlx::Error::Database(database)
                        if database.constraint() == Some(RESULT_UNIQUE_CONSTRAINT) =>
                    {
                        StorageError::ChangeAlreadyProposed
                    }
                    sqlx::Error::Database(database)
                        if database.constraint() == Some(ONE_OPEN_CONSTRAINT) =>
                    {
                        StorageError::TaskHasOpenChange
                    }
                    other => StorageError::Database(other),
                })?;

                sqlx::query("UPDATE tasks SET status = $1, version = version + 1 WHERE id = $2")
                    .bind(TaskStatus::ChangeProposed.as_str())
                    .bind(task_id.0)
                    .execute(&mut **transaction)
                    .await?;

                let response = ChangeResponse::from(row);
                // The worker integrates the change from its own queue.
                let change_event = NewEvent::new(
                    "change",
                    response.id.0,
                    "io.magentos.change.proposed.v1",
                    &response,
                )?
                .also_to(OutboxDestination::Integration);
                // The task's own history records its state transitions too.
                let task_event = NewEvent::new(
                    "task",
                    task_id.0,
                    TASK_CHANGE_PROPOSED,
                    &TaskChangeProposed {
                        task_id,
                        change_id: response.id,
                        agent_id: agent.agent_id,
                        lease_epoch: lease.epoch,
                        result_sha: response.result_sha.clone(),
                    },
                )?;
                let mut events = vec![change_event, task_event];
                events.extend(
                    crate::integration::spawn_verification(
                        transaction,
                        &response,
                        agent.agent_id.0,
                    )
                    .await?,
                );
                Ok(Executed { response, events })
            },
        )
        .await
    }

    /// Returns one proposed change.
    ///
    /// Not `get_change`: that name reads one change log entry. With a
    /// `project` scope, a change of another project is reported as not found.
    pub async fn get_proposed_change(
        &self,
        change_id: ChangeId,
        project: Option<ProjectId>,
    ) -> Result<ChangeResponse, StorageError> {
        sqlx::query_as::<_, ChangeRow>(&format!(
            "SELECT {CHANGE_COLUMNS} FROM changes
             WHERE id = $1 AND ($2::uuid IS NULL OR task_id IN (
                 SELECT task.id FROM tasks task
                 JOIN repositories repository ON repository.id = task.repository_id
                 WHERE repository.project_id = $2
             ))"
        ))
        .bind(change_id.0)
        .bind(project.map(|id| id.0))
        .fetch_optional(&self.pool)
        .await?
        .map(ChangeResponse::from)
        .ok_or(StorageError::ChangeNotFound)
    }

    /// Returns every change proposed for a task, oldest first.
    ///
    /// After a lost propose response, a retry with a new key is refused because
    /// the task already moved on; listing is how the agent finds the change it
    /// created. With a `project` scope, a task of another project is reported
    /// as not found rather than as having no changes.
    pub async fn list_proposed_changes(
        &self,
        task_id: TaskId,
        project: Option<ProjectId>,
    ) -> Result<Vec<ChangeResponse>, StorageError> {
        self.query_changes(
            &ChangeFilter {
                task_id: Some(task_id),
                ..ChangeFilter::default()
            },
            project,
        )
        .await
    }

    /// Lists changes oldest first, filtered by task, repository, and state.
    ///
    /// Without a task the limit defaults to 50 and is capped at 200; for one
    /// task every change is returned unless a limit is given. With a `project`
    /// scope, a task of another project is reported as not found.
    pub async fn query_changes(
        &self,
        filter: &ChangeFilter,
        project: Option<ProjectId>,
    ) -> Result<Vec<ChangeResponse>, StorageError> {
        if let Some(task_id) = filter.task_id {
            self.ensure_task_visible(task_id, project).await?;
        }
        let limit = match (filter.task_id, filter.limit) {
            (Some(_), None) => i64::MAX,
            (_, limit) => i64::from(
                limit
                    .unwrap_or(DEFAULT_CHANGE_LIST_LIMIT)
                    .clamp(1, MAX_CHANGE_LIST_LIMIT),
            ),
        };
        let rows = sqlx::query_as::<_, ChangeRow>(&format!(
            "SELECT {CHANGE_COLUMNS} FROM changes
             WHERE ($1::uuid IS NULL OR task_id = $1)
               AND ($2::text IS NULL OR status = $2)
               AND ($3::uuid IS NULL OR task_id IN (
                   SELECT id FROM tasks WHERE repository_id = $3
               ))
               AND ($4::uuid IS NULL OR task_id IN (
                   SELECT task.id FROM tasks task
                   JOIN repositories repository ON repository.id = task.repository_id
                   WHERE repository.project_id = $4
               ))
               AND ($6::uuid IS NULL OR task_id IN (
                   SELECT task.id FROM tasks task
                   JOIN repositories repository ON repository.id = task.repository_id
                   WHERE repository.project_id = $6
               ))
             ORDER BY created_at, id
             LIMIT $5"
        ))
        .bind(filter.task_id.map(|id| id.0))
        .bind(filter.status.map(ChangeStatus::as_str))
        .bind(filter.repository_id.map(|id| id.0))
        .bind(project.map(|id| id.0))
        .bind(limit)
        .bind(filter.project_id.map(|id| id.0))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(ChangeResponse::from).collect())
    }

    async fn ensure_task_visible(
        &self,
        task_id: TaskId,
        project: Option<ProjectId>,
    ) -> Result<(), StorageError> {
        let task_visible: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM tasks task
                 JOIN repositories repository ON repository.id = task.repository_id
                 WHERE task.id = $1 AND ($2::uuid IS NULL OR repository.project_id = $2)
             )",
        )
        .bind(task_id.0)
        .bind(project.map(|id| id.0))
        .fetch_one(&self.pool)
        .await?;
        if !task_visible {
            return Err(StorageError::TaskNotFound);
        }
        Ok(())
    }
}

/// The rules that decide whether `request` may be proposed for a task right now.
///
/// Shared by the read-only preparation and the authoritative transaction so the
/// two cannot drift. The epoch is compared first, so a superseded holder is told
/// its epoch is stale rather than that it never held a lease.
fn ensure_can_propose(
    status: TaskStatus,
    lease: Option<LeaseRow>,
    now: DateTime<Utc>,
    agent_id: AgentId,
    request: &ProposeChangeRequest,
) -> Result<LeaseRow, StorageError> {
    ensure_lease_usable(status, lease, now, agent_id, request.lease_epoch)
}

/// Whether `agent_id` holds lease `lease_epoch` of a task it may still work
/// on: what both a proposal and a push to the lease's branch require.
fn ensure_lease_usable(
    status: TaskStatus,
    lease: Option<LeaseRow>,
    now: DateTime<Utc>,
    agent_id: AgentId,
    lease_epoch: i64,
) -> Result<LeaseRow, StorageError> {
    let lease = verify_lease_holder(lease, agent_id.0, lease_epoch)?;
    if !status.can_propose() {
        return Err(StorageError::TaskNotProposable);
    }
    if lease.expires_at <= now {
        return Err(StorageError::LeaseExpired);
    }
    Ok(lease)
}

/// What the Git proxy needs to accept a push to a task branch.
#[derive(Debug)]
pub struct PushTarget {
    /// The task's immutable baseline, which the pushed commit must descend from.
    pub base_sha: String,
    /// Remote of the task's repository, where the push is forwarded.
    pub git_remote_url: Url,
    /// Connection that reaches the repository, if it has one.
    pub connection_id: Option<ConnectionId>,
}

struct LeaseSnapshot {
    status: TaskStatus,
    lease: Option<LeaseRow>,
    now: DateTime<Utc>,
    base_sha: String,
    repository_id: RepositoryId,
    git_remote_url: Url,
    default_ref: String,
    connection_id: Option<ConnectionId>,
}

#[derive(FromRow)]
struct ProposalRow {
    status: String,
    base_sha: String,
    repository_id: Uuid,
    git_remote_url: String,
    default_ref: String,
    connection_id: Option<Uuid>,
    lease_holder_id: Option<Uuid>,
    lease_epoch: Option<i64>,
    lease_expires_at: Option<DateTime<Utc>>,
    lease_holder_harness: Option<String>,
    lease_holder_model: Option<String>,
    now: DateTime<Utc>,
}

#[derive(FromRow)]
pub(crate) struct ChangeRow {
    id: Uuid,
    task_id: Uuid,
    proposed_by: Uuid,
    lease_epoch: i64,
    agent_harness: Option<String>,
    agent_model: Option<String>,
    base_sha: String,
    result_sha: String,
    branch: String,
    status: String,
    version: i64,
    created_at: DateTime<Utc>,
}

impl From<ChangeRow> for ChangeResponse {
    fn from(row: ChangeRow) -> Self {
        Self {
            id: ChangeId(row.id),
            mrn: magentos_contracts::Mrn::new("change", row.id),
            task_id: TaskId(row.task_id),
            proposed_by: AgentId(row.proposed_by),
            lease_epoch: row.lease_epoch,
            agent_harness: row.agent_harness,
            agent_model: row.agent_model,
            base_sha: row.base_sha,
            result_sha: row.result_sha,
            branch: row.branch,
            status: row.status,
            version: row.version,
            created_at: row.created_at,
        }
    }
}
