//! Pull-request integration of proposed changes: the pull request and the
//! evidence the worker observes, the operator's verdicts, and how each change
//! ends.
//!
//! The worker talks to the Git host outside any transaction and records what
//! it saw here. Each write locks the change row first, so a verdict and an
//! observation of the same change are serialized: whichever commits second
//! sees the other's outcome, and exactly one of them goes on to merge.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    ChangeCheckResponse, ChangeId, ChangeIntegrationResponse, ChangeResponse, ChangeReviewResponse,
    ConnectionId, ProjectId, PullRequestResponse, RepositoryId, RepositoryResponse, RequeueCause,
    ReviewChangeRequest, TASK_COMPLETED, TASK_FAILED, TASK_REQUEUED, TaskChangeEnded, TaskId,
    TaskRequeued, UpdateRepositoryRequest, UserId, validate_review_change,
    validate_update_repository,
};
use magentos_domain::{ChangeStatus, TaskStatus};
use serde::Serialize;
use sqlx::{FromRow, Postgres, Transaction};
use url::Url;
use uuid::Uuid;

use crate::{
    RepositoryRow, StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    changes::{CHANGE_COLUMNS, ChangeRow},
    command::{Audited, Executed, NewEvent, append_event, request_hash},
    count, lock_task,
    outbox::OutboxDestination,
};

const CHANGE_APPROVE_SCOPE: &str = "changes.approve";
const CHANGE_REJECT_SCOPE: &str = "changes.reject";
const REPOSITORY_UPDATE_SCOPE: &str = "repositories.update";
/// Longest outcome kept, in characters, as the schema allows.
const MAX_OUTCOME_LENGTH: usize = 500;

/// Everything the worker needs to integrate one change, read without a
/// transaction.
#[derive(Debug)]
pub struct IntegrationTarget {
    pub change: ChangeResponse,
    /// Title of the change's task, for the pull request.
    pub task_title: String,
    /// Remote of the task's repository.
    pub git_remote_url: Url,
    /// Ref the repository integrates into, such as `refs/heads/main`.
    pub default_ref: String,
    /// Connection that reaches the repository, if it has one.
    pub connection_id: Option<ConnectionId>,
    /// Approvals the repository requires.
    pub required_approvals: u32,
    /// How the worker merges: `merge`, `squash`, or `rebase`.
    pub merge_method: String,
    /// Approvals given so far.
    pub approvals: u32,
    /// The pull request, once one was recorded.
    pub pull_request: Option<PullRequestResponse>,
}

impl IntegrationTarget {
    /// Short name of the branch the change lands on: `main` for
    /// `refs/heads/main`.
    pub fn target_branch(&self) -> &str {
        self.default_ref
            .strip_prefix("refs/heads/")
            .unwrap_or(&self.default_ref)
    }
}

/// The latest run of one check, as the worker read it from the Git host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservedCheck {
    pub name: String,
    pub commit_sha: String,
    pub app_slug: Option<String>,
    /// `queued`, `in_progress`, or `completed`.
    pub status: &'static str,
    /// Once completed, how, such as `success`.
    pub conclusion: Option<&'static str>,
    pub completed_at: Option<DateTime<Utc>>,
}

/// Where a change stands after a write, and whether it has the approvals to
/// be merged, both read under the change's lock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Standing {
    pub status: ChangeStatus,
    pub approvals: u32,
    pub required_approvals: u32,
}

impl Standing {
    /// Whether the worker may merge it now.
    pub fn may_merge(self) -> bool {
        self.status == ChangeStatus::Validated && self.approvals >= self.required_approvals
    }
}

/// How an open change ends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Ending {
    /// The pull request was merged into the target branch.
    Integrated { merge_sha: String },
    /// The base moved, the branch moved, or the host refused to merge.
    Stale { reason: String },
    /// A check failed or the pull request was closed.
    Rejected { reason: String },
}

#[derive(FromRow)]
struct TargetRow {
    #[sqlx(flatten)]
    change: ChangeRow,
    task_title: String,
    git_remote_url: String,
    default_ref: String,
    connection_id: Option<Uuid>,
    required_approvals: i32,
    merge_method: String,
    approvals: i32,
    pull_request_number: Option<i64>,
    pull_request_url: Option<String>,
    target_branch: Option<String>,
}

#[derive(FromRow)]
struct CheckRow {
    name: String,
    commit_sha: String,
    app_slug: Option<String>,
    status: String,
    conclusion: Option<String>,
    completed_at: Option<DateTime<Utc>>,
    observed_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct ReviewRow {
    verdict: String,
    user_id: Option<Uuid>,
    note: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct LockedChange {
    task_id: Uuid,
    status: String,
    required_approvals: i32,
}

/// Payload of the events that move a change.
#[derive(Serialize)]
struct ChangeMoved<'a> {
    change_id: ChangeId,
    task_id: TaskId,
    status: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

fn pull_request(
    number: Option<i64>,
    url: Option<String>,
    target_branch: Option<String>,
) -> Option<PullRequestResponse> {
    Some(PullRequestResponse {
        number: u64::try_from(number?).ok()?,
        url: url?,
        target_branch: target_branch?,
    })
}

impl Store {
    /// Reads what the worker needs to integrate `change_id`.
    pub async fn integration_target(
        &self,
        change_id: ChangeId,
    ) -> Result<IntegrationTarget, StorageError> {
        let columns = CHANGE_COLUMNS
            .split(", ")
            .map(|column| format!("change.{}", column.trim()))
            .collect::<Vec<_>>()
            .join(", ");
        let row = sqlx::query_as::<_, TargetRow>(&format!(
            "SELECT {columns},
                    task.title AS task_title,
                    repository.git_remote_url, repository.default_ref, repository.connection_id,
                    repository.required_approvals, repository.merge_method,
                    (SELECT count(*)::int FROM change_reviews review
                     WHERE review.change_id = change.id AND review.verdict = 'approved')
                        AS approvals,
                    integration.pull_request_number, integration.pull_request_url,
                    integration.target_branch
             FROM changes change
             JOIN tasks task ON task.id = change.task_id
             JOIN repositories repository ON repository.id = task.repository_id
             LEFT JOIN change_integrations integration ON integration.change_id = change.id
             WHERE change.id = $1"
        ))
        .bind(change_id.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(StorageError::ChangeNotFound)?;
        Ok(IntegrationTarget {
            change: row.change.into(),
            task_title: row.task_title,
            git_remote_url: row.git_remote_url.parse()?,
            default_ref: row.default_ref,
            connection_id: row.connection_id.map(ConnectionId),
            required_approvals: count(row.required_approvals),
            merge_method: row.merge_method,
            approvals: count(row.approvals),
            pull_request: pull_request(
                row.pull_request_number,
                row.pull_request_url,
                row.target_branch,
            ),
        })
    }

    /// Records the pull request that carries `change_id`, which moves a
    /// `proposed` change to `validating`. A repeat changes nothing.
    pub async fn record_pull_request(
        &self,
        change_id: ChangeId,
        pull_request: &PullRequestResponse,
    ) -> Result<Standing, StorageError> {
        let mut transaction = self.begin_change("changes.integrate").await?;
        let locked = lock_change(&mut transaction, change_id).await?;
        let mut status = parse_status(&locked.status)?;
        if status.is_open() {
            sqlx::query(
                "INSERT INTO change_integrations
                    (change_id, task_id, pull_request_number, pull_request_url, target_branch)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (change_id) DO UPDATE
                 SET pull_request_number = EXCLUDED.pull_request_number,
                     pull_request_url = EXCLUDED.pull_request_url,
                     target_branch = EXCLUDED.target_branch
                 WHERE (change_integrations.pull_request_number,
                        change_integrations.pull_request_url,
                        change_integrations.target_branch)
                       IS DISTINCT FROM
                       (EXCLUDED.pull_request_number, EXCLUDED.pull_request_url,
                        EXCLUDED.target_branch)",
            )
            .bind(change_id.0)
            .bind(locked.task_id)
            .bind(i64::try_from(pull_request.number).unwrap_or(i64::MAX))
            .bind(&pull_request.url)
            .bind(&pull_request.target_branch)
            .execute(&mut *transaction)
            .await?;
            if status == ChangeStatus::Proposed {
                status = move_change(
                    &mut transaction,
                    change_id,
                    TaskId(locked.task_id),
                    status,
                    ChangeStatus::Validating,
                    None,
                )
                .await?;
            }
        }
        let standing = standing(&mut transaction, change_id, status, &locked).await?;
        transaction.commit().await?;
        Ok(standing)
    }

    /// Records the latest run of each check on the result commit, and moves a
    /// `validating` change to `validated` when `passed`.
    ///
    /// Only runs that changed are written, so polling a stable result adds
    /// nothing to the change log.
    pub async fn record_checks(
        &self,
        change_id: ChangeId,
        checks: &[ObservedCheck],
        passed: bool,
    ) -> Result<Standing, StorageError> {
        let mut transaction = self.begin_change("changes.observe").await?;
        let locked = lock_change(&mut transaction, change_id).await?;
        let mut status = parse_status(&locked.status)?;
        if status.is_open() {
            for check in checks {
                sqlx::query(
                    "INSERT INTO change_checks
                        (change_id, task_id, name, commit_sha, app_slug, status, conclusion,
                         completed_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT (change_id, name) DO UPDATE
                     SET commit_sha = EXCLUDED.commit_sha,
                         app_slug = EXCLUDED.app_slug,
                         status = EXCLUDED.status,
                         conclusion = EXCLUDED.conclusion,
                         completed_at = EXCLUDED.completed_at,
                         observed_at = now()
                     WHERE (change_checks.commit_sha, change_checks.app_slug,
                            change_checks.status, change_checks.conclusion,
                            change_checks.completed_at)
                           IS DISTINCT FROM
                           (EXCLUDED.commit_sha, EXCLUDED.app_slug, EXCLUDED.status,
                            EXCLUDED.conclusion, EXCLUDED.completed_at)",
                )
                .bind(change_id.0)
                .bind(locked.task_id)
                .bind(&check.name)
                .bind(&check.commit_sha)
                .bind(&check.app_slug)
                .bind(check.status)
                .bind(check.conclusion)
                .bind(check.completed_at)
                .execute(&mut *transaction)
                .await?;
            }
            if passed && status == ChangeStatus::Validating {
                status = move_change(
                    &mut transaction,
                    change_id,
                    TaskId(locked.task_id),
                    status,
                    ChangeStatus::Validated,
                    None,
                )
                .await?;
            }
        }
        let standing = standing(&mut transaction, change_id, status, &locked).await?;
        transaction.commit().await?;
        Ok(standing)
    }

    /// Ends an open change and moves its task on: `completed` once
    /// integrated, otherwise back to `ready` while it has attempts left, or
    /// `failed`. Returns `false`, changing nothing, when the change already
    /// ended, so a redelivered outcome is harmless.
    pub async fn end_change(
        &self,
        change_id: ChangeId,
        ending: &Ending,
    ) -> Result<bool, StorageError> {
        let mut transaction = self.begin_change("changes.integrate").await?;
        let locked = lock_change(&mut transaction, change_id).await?;
        let status = parse_status(&locked.status)?;
        if !status.is_open() {
            transaction.commit().await?;
            return Ok(false);
        }
        finish(
            &mut transaction,
            change_id,
            TaskId(locked.task_id),
            status,
            ending,
        )
        .await?;
        transaction.commit().await?;
        Ok(true)
    }

    /// Records an operator's approval of an open change. When the change is
    /// already `validated` and this approval completes the policy, the merge
    /// is queued for the worker; a change still being validated is merged by
    /// the worker as soon as its evidence passes.
    pub async fn approve_change(
        &self,
        change_id: ChangeId,
        request: ReviewChangeRequest,
        actor: Option<UserId>,
        project: Option<ProjectId>,
        idempotency_key: &str,
    ) -> Result<ChangeIntegrationResponse, StorageError> {
        validate_review_change(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(CHANGE_APPROVE_SCOPE, &(change_id, &request, actor))?;
        self.run_command(
            CHANGE_APPROVE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                ensure_change_in_project(transaction, change_id, project).await?;
                let locked = lock_change(transaction, change_id).await?;
                let status = parse_status(&locked.status)?;
                if !status.is_open() {
                    return Err(StorageError::ChangeNotOpen);
                }
                insert_review(transaction, change_id, &locked, "approved", actor, &request).await?;
                let standing = standing(transaction, change_id, status, &locked).await?;
                let mut event = NewEvent::new(
                    "change",
                    change_id.0,
                    "io.magentos.change.approved.v1",
                    &Audited::new(
                        actor,
                        &serde_json::json!({
                            "change_id": change_id,
                            "task_id": TaskId(locked.task_id),
                            "approvals": standing.approvals,
                            "required_approvals": standing.required_approvals,
                            "note": request.note,
                        }),
                    ),
                )?;
                if standing.may_merge() {
                    event = event.also_to(OutboxDestination::Integration);
                }
                let response = read_integration(transaction, change_id).await?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// Records an operator's rejection of an open change, which ends it at
    /// once and moves its task on as [`Store::end_change`] does.
    pub async fn reject_change(
        &self,
        change_id: ChangeId,
        request: ReviewChangeRequest,
        actor: Option<UserId>,
        project: Option<ProjectId>,
        idempotency_key: &str,
    ) -> Result<ChangeIntegrationResponse, StorageError> {
        validate_review_change(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(CHANGE_REJECT_SCOPE, &(change_id, &request, actor))?;
        self.run_command(
            CHANGE_REJECT_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                ensure_change_in_project(transaction, change_id, project).await?;
                let locked = lock_change(transaction, change_id).await?;
                let status = parse_status(&locked.status)?;
                if !status.is_open() {
                    return Err(StorageError::ChangeNotOpen);
                }
                insert_review(transaction, change_id, &locked, "rejected", actor, &request).await?;
                let reason = match request.note.as_deref() {
                    Some(note) if !note.trim().is_empty() => {
                        format!("rejected by the operator: {note}")
                    }
                    _ => "rejected by the operator".to_owned(),
                };
                finish(
                    transaction,
                    change_id,
                    TaskId(locked.task_id),
                    status,
                    &Ending::Rejected { reason },
                )
                .await?;
                let response = read_integration(transaction, change_id).await?;
                Ok(Executed {
                    response,
                    events: Vec::new(),
                })
            },
        )
        .await
    }

    /// Where a change's integration stands. With a `project` scope, a change
    /// of another project is reported as not found.
    pub async fn change_integration(
        &self,
        change_id: ChangeId,
        project: Option<ProjectId>,
    ) -> Result<ChangeIntegrationResponse, StorageError> {
        let mut transaction = self.begin_read().await?;
        ensure_change_in_project(&mut transaction, change_id, project).await?;
        let response = read_integration(&mut transaction, change_id).await?;
        transaction.commit().await?;
        Ok(response)
    }

    /// Changes a repository's integration policy.
    pub async fn update_repository(
        &self,
        repository_id: RepositoryId,
        request: UpdateRepositoryRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<RepositoryResponse, StorageError> {
        validate_update_repository(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(REPOSITORY_UPDATE_SCOPE, &(repository_id, &request))?;
        self.run_command(
            REPOSITORY_UPDATE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, RepositoryRow>(&format!(
                    "UPDATE repositories
                     SET required_approvals = COALESCE($2, required_approvals),
                         merge_method = COALESCE($3, merge_method),
                         name = COALESCE($4, name),
                         git_remote_url = COALESCE($5, git_remote_url),
                         default_ref = COALESCE($6, default_ref)
                     WHERE id = $1
                     RETURNING {}",
                    crate::REPOSITORY_COLUMNS
                ))
                .bind(repository_id.0)
                .bind(
                    request
                        .required_approvals
                        .map(|approvals| i32::try_from(approvals).unwrap_or(i32::MAX)),
                )
                .bind(&request.merge_method)
                .bind(&request.name)
                .bind(request.git_remote_url.as_ref().map(ToString::to_string))
                .bind(request.default_ref.as_deref().map(full_ref))
                .fetch_optional(&mut **transaction)
                .await
                .map_err(|error| crate::catalog::unique_as(error, || StorageError::NameTaken))?
                .ok_or(StorageError::RepositoryNotFound)?;
                let response = RepositoryResponse::try_from(row)?;
                let event = NewEvent::new(
                    "repository",
                    response.id.0,
                    "io.magentos.repository.updated.v1",
                    &Audited::new(actor, &response),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }
}

/// A branch name as the full ref repositories store.
fn full_ref(name: &str) -> String {
    if name.starts_with("refs/") {
        name.to_owned()
    } else {
        format!("refs/heads/{name}")
    }
}

fn parse_status(status: &str) -> Result<ChangeStatus, StorageError> {
    ChangeStatus::parse(status).map_err(|error| StorageError::InvalidTaskState(error.to_string()))
}

/// Locks a change row with its repository's policy.
async fn lock_change(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
) -> Result<LockedChange, StorageError> {
    sqlx::query_as::<_, LockedChange>(
        "SELECT change.task_id, change.status, repository.required_approvals
         FROM changes change
         JOIN tasks task ON task.id = change.task_id
         JOIN repositories repository ON repository.id = task.repository_id
         WHERE change.id = $1
         FOR UPDATE OF change",
    )
    .bind(change_id.0)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(StorageError::ChangeNotFound)
}

async fn ensure_change_in_project(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
    project: Option<ProjectId>,
) -> Result<(), StorageError> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM changes change
         JOIN tasks task ON task.id = change.task_id
         JOIN repositories repository ON repository.id = task.repository_id
         WHERE change.id = $1 AND ($2::uuid IS NULL OR repository.project_id = $2)",
    )
    .bind(change_id.0)
    .bind(project.map(|project| project.0))
    .fetch_optional(&mut **transaction)
    .await?;
    found.map(|_| ()).ok_or(StorageError::ChangeNotFound)
}

async fn standing(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
    status: ChangeStatus,
    locked: &LockedChange,
) -> Result<Standing, StorageError> {
    let approvals: i32 = sqlx::query_scalar(
        "SELECT count(*)::int FROM change_reviews WHERE change_id = $1 AND verdict = 'approved'",
    )
    .bind(change_id.0)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(Standing {
        status,
        approvals: count(approvals),
        required_approvals: count(locked.required_approvals),
    })
}

async fn insert_review(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
    locked: &LockedChange,
    verdict: &str,
    actor: Option<UserId>,
    request: &ReviewChangeRequest,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO change_reviews (id, change_id, task_id, verdict, user_id, note)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::new_v4())
    .bind(change_id.0)
    .bind(locked.task_id)
    .bind(verdict)
    .bind(actor.map(|user| user.0))
    .bind(
        request
            .note
            .as_deref()
            .filter(|note| !note.trim().is_empty()),
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Moves a locked change from `from` to `to` and records the event.
async fn move_change(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
    task_id: TaskId,
    from: ChangeStatus,
    to: ChangeStatus,
    reason: Option<&str>,
) -> Result<ChangeStatus, StorageError> {
    let to = from
        .transition(to)
        .map_err(|error| StorageError::InvalidTaskState(error.to_string()))?;
    sqlx::query("UPDATE changes SET status = $2, version = version + 1 WHERE id = $1")
        .bind(change_id.0)
        .bind(to.as_str())
        .execute(&mut **transaction)
        .await?;
    let event_type = match to {
        ChangeStatus::Validating => "io.magentos.change.validating.v1",
        ChangeStatus::Validated => "io.magentos.change.validated.v1",
        ChangeStatus::Integrated => "io.magentos.change.integrated.v1",
        ChangeStatus::Stale => "io.magentos.change.stale.v1",
        ChangeStatus::Rejected => "io.magentos.change.rejected.v1",
        ChangeStatus::Proposed => "io.magentos.change.proposed.v1",
    };
    let event = NewEvent::new(
        "change",
        change_id.0,
        event_type,
        &ChangeMoved {
            change_id,
            task_id,
            status: to.as_str(),
            reason,
        },
    )?;
    append_event(transaction, &event).await?;
    Ok(to)
}

/// Ends a locked open change and moves its task on.
async fn finish(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
    task_id: TaskId,
    status: ChangeStatus,
    ending: &Ending,
) -> Result<(), StorageError> {
    let (to, reason, merge_sha) = match ending {
        Ending::Integrated { merge_sha } => (ChangeStatus::Integrated, None, Some(merge_sha)),
        Ending::Stale { reason } => (ChangeStatus::Stale, Some(reason.as_str()), None),
        Ending::Rejected { reason } => (ChangeStatus::Rejected, Some(reason.as_str()), None),
    };
    let reason = reason.map(|reason| reason.chars().take(MAX_OUTCOME_LENGTH).collect::<String>());
    move_change(
        transaction,
        change_id,
        task_id,
        status,
        to,
        reason.as_deref(),
    )
    .await?;
    sqlx::query(
        "UPDATE change_integrations
         SET outcome = COALESCE($2, outcome),
             merge_sha = COALESCE($3, merge_sha),
             merged_at = CASE WHEN $3::text IS NULL THEN merged_at ELSE now() END
         WHERE change_id = $1",
    )
    .bind(change_id.0)
    .bind(reason.as_deref())
    .bind(merge_sha.map(|sha| sha.to_ascii_lowercase()))
    .execute(&mut **transaction)
    .await?;

    let task = lock_task(transaction, task_id).await?;
    let Some(next) = task.status.after_change(
        to == ChangeStatus::Integrated,
        count(task.attempts),
        count(task.max_attempts),
    ) else {
        return Ok(());
    };
    // The lease ends with the change: the next attempt claims a new epoch.
    sqlx::query(
        "UPDATE leases SET expires_at = LEAST(expires_at, now()),
             ended_at = COALESCE(ended_at, now()),
             ending = COALESCE(ending, 'change_ended')
         WHERE resource_type = $1 AND resource_id = $2",
    )
    .bind(TASK_LEASE_RESOURCE_TYPE)
    .bind(task_id.0)
    .execute(&mut **transaction)
    .await?;
    sqlx::query("UPDATE tasks SET status = $2, version = version + 1 WHERE id = $1")
        .bind(task_id.0)
        .bind(next.as_str())
        .execute(&mut **transaction)
        .await?;
    let lease_epoch: i64 = sqlx::query_scalar("SELECT lease_epoch FROM changes WHERE id = $1")
        .bind(change_id.0)
        .fetch_one(&mut **transaction)
        .await?;
    let ended = TaskChangeEnded {
        change_id,
        task_id,
        status: next.as_str().to_owned(),
        reason,
        lease_epoch: Some(lease_epoch),
    };
    let event = match next {
        TaskStatus::Completed => NewEvent::new("task", task_id.0, TASK_COMPLETED, &ended)?,
        TaskStatus::Ready => NewEvent::new(
            "task",
            task_id.0,
            TASK_REQUEUED,
            &TaskRequeued {
                task_id,
                cause: RequeueCause::Change {
                    change_id,
                    status: ended.status,
                    reason: ended.reason,
                    lease_epoch: ended.lease_epoch,
                },
            },
        )?,
        _ => NewEvent::new("task", task_id.0, TASK_FAILED, &ended)?,
    };
    append_event(transaction, &event).await?;
    Ok(())
}

async fn read_integration(
    transaction: &mut Transaction<'_, Postgres>,
    change_id: ChangeId,
) -> Result<ChangeIntegrationResponse, StorageError> {
    let (status, required_approvals, merge_method, number, url, target_branch, merge_sha, outcome) =
        sqlx::query_as::<
            _,
            (
                String,
                i32,
                String,
                Option<i64>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
            ),
        >(
            "SELECT change.status, repository.required_approvals, repository.merge_method,
                    integration.pull_request_number, integration.pull_request_url,
                    integration.target_branch, integration.merge_sha, integration.outcome
             FROM changes change
             JOIN tasks task ON task.id = change.task_id
             JOIN repositories repository ON repository.id = task.repository_id
             LEFT JOIN change_integrations integration ON integration.change_id = change.id
             WHERE change.id = $1",
        )
        .bind(change_id.0)
        .fetch_optional(&mut **transaction)
        .await?
        .ok_or(StorageError::ChangeNotFound)?;
    let checks = sqlx::query_as::<_, CheckRow>(
        "SELECT name, commit_sha, app_slug, status, conclusion, completed_at, observed_at
         FROM change_checks WHERE change_id = $1 ORDER BY name",
    )
    .bind(change_id.0)
    .fetch_all(&mut **transaction)
    .await?
    .into_iter()
    .map(|row| ChangeCheckResponse {
        name: row.name,
        commit_sha: row.commit_sha,
        app_slug: row.app_slug,
        status: row.status,
        conclusion: row.conclusion,
        completed_at: row.completed_at,
        observed_at: row.observed_at,
    })
    .collect();
    let reviews = sqlx::query_as::<_, ReviewRow>(
        "SELECT verdict, user_id, note, created_at FROM change_reviews
         WHERE change_id = $1 ORDER BY created_at, id",
    )
    .bind(change_id.0)
    .fetch_all(&mut **transaction)
    .await?
    .into_iter()
    .map(|row| ChangeReviewResponse {
        verdict: row.verdict,
        user_id: row.user_id.map(UserId),
        note: row.note,
        created_at: row.created_at,
    })
    .collect();
    Ok(ChangeIntegrationResponse {
        change_id,
        status,
        pull_request: pull_request(number, url, target_branch),
        checks,
        reviews,
        required_approvals: count(required_approvals),
        merge_method,
        merge_sha,
        outcome,
    })
}
