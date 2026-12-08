//! Live attempts: what runners report about the leases they hold, kept for a
//! short time so people can watch (`docs/adr/0007`).
//!
//! These rows are not in the change log and a report keeps no idempotency
//! record: lines are stored once per number.

use std::time::Duration;

use chrono::{DateTime, Utc};
use magentos_contracts::{
    ActivityReport, AgentId, AgentPrincipal, AttemptActivity, AttemptOutputPage, LivePhase,
    MAX_ATTEMPT_OUTPUT_BYTES, MAX_OUTPUT_PAGE, OutputLine, OutputSource, ProjectId,
    ReportAttemptRequest, ReportAttemptResponse, TaskId, UserId, validate_report_attempt,
};
use sqlx::{
    FromRow, PgPool,
    postgres::{PgListener, PgPoolOptions},
};
use uuid::Uuid;

use crate::{
    StorageError, Store, current_lease, database_now, ensure_task_in_project, verify_lease_holder,
};

/// The channel notified, with the task's id, when a report commits.
pub const ATTEMPTS_CHANNEL: &str = "io.magentos.attempts";

/// How long after a lease ends its holder may still report, so the last lines
/// of an attempt are not lost.
const REPORT_GRACE: chrono::Duration = chrono::Duration::seconds(60);

/// Announcements of reports, received after each is visible.
pub struct AttemptListener {
    listener: PgListener,
    store: PgPool,
}

impl AttemptListener {
    /// The task of the next report; `None` when the connection was lost and
    /// reports may have been missed. Fails once the store's pool is closed.
    pub async fn next(&mut self) -> Result<Option<TaskId>, StorageError> {
        loop {
            let received = tokio::select! {
                received = self.listener.try_recv() => received?,
                () = self.store.close_event() => return Err(sqlx::Error::PoolClosed.into()),
            };
            let Some(notification) = received else {
                return Ok(None);
            };
            if let Ok(task) = notification.payload().parse() {
                return Ok(Some(TaskId(task)));
            }
        }
    }
}

const ACTIVITY_COLUMNS: &str = "activity.task_id, activity.lease_epoch, activity.agent_id, \
    repository.project_id, activity.phase, activity.round, activity.input_tokens, \
    activity.output_tokens, activity.truncated, activity.last_output_at, activity.updated_at";

const ACTIVITY_FROM: &str = "attempt_activity activity \
    JOIN tasks task ON task.id = activity.task_id \
    JOIN repositories repository ON repository.id = task.repository_id \
    JOIN projects project ON project.id = repository.project_id";

#[derive(FromRow)]
struct ActivityRow {
    task_id: Uuid,
    lease_epoch: i64,
    agent_id: Uuid,
    project_id: Uuid,
    phase: String,
    round: i32,
    input_tokens: i64,
    output_tokens: i64,
    truncated: bool,
    last_output_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

impl ActivityRow {
    fn into_activity(self) -> Result<AttemptActivity, StorageError> {
        Ok(AttemptActivity {
            task_id: TaskId(self.task_id),
            lease_epoch: self.lease_epoch,
            agent_id: AgentId(self.agent_id),
            project_id: ProjectId(self.project_id),
            activity: ActivityReport {
                // The schema's checks keep these in range.
                phase: LivePhase::parse(&self.phase).ok_or(StorageError::InvalidAttempt)?,
                round: u32::try_from(self.round).map_err(|_| StorageError::InvalidAttempt)?,
                input_tokens: u64::try_from(self.input_tokens)
                    .map_err(|_| StorageError::InvalidAttempt)?,
                output_tokens: u64::try_from(self.output_tokens)
                    .map_err(|_| StorageError::InvalidAttempt)?,
            },
            truncated: self.truncated,
            last_output_at: self.last_output_at,
            updated_at: self.updated_at,
        })
    }
}

impl Store {
    /// Records what the holder of a lease says its attempt is doing, and the
    /// output it sends, up to [`MAX_ATTEMPT_OUTPUT_BYTES`] per attempt. Lines
    /// already stored are ignored. Refused for a superseded epoch, another
    /// holder, or a lease that ended more than a minute ago.
    pub async fn report_attempt(
        &self,
        agent: AgentPrincipal,
        task_id: TaskId,
        request: &ReportAttemptRequest,
    ) -> Result<ReportAttemptResponse, StorageError> {
        validate_report_attempt(request).map_err(StorageError::InvalidRequest)?;
        let mut transaction = self.begin_change("attempts.report").await?;
        ensure_task_in_project(&mut transaction, task_id, agent.project_id).await?;
        // Locking the lease row also serializes the reports of one attempt,
        // which keeps the size limit exact.
        let lease = current_lease(&mut transaction, task_id).await?;
        let lease = verify_lease_holder(lease, agent.agent_id.0, request.lease_epoch)?;
        if lease.expires_at + REPORT_GRACE <= database_now(&mut transaction).await? {
            return Err(StorageError::LeaseExpired);
        }

        let (mut bytes, mut truncated): (i64, bool) = sqlx::query_as(
            "SELECT output_bytes, truncated FROM attempt_activity
             WHERE task_id = $1 AND lease_epoch = $2",
        )
        .bind(task_id.0)
        .bind(lease.epoch)
        .fetch_optional(&mut *transaction)
        .await?
        .unwrap_or((0, false));
        let mut stored = false;
        for line in &request.lines {
            let size = i64::try_from(line.text.len()).unwrap_or(i64::MAX);
            if truncated || bytes.saturating_add(size) > MAX_ATTEMPT_OUTPUT_BYTES {
                truncated = true;
                break;
            }
            let added = sqlx::query(
                "INSERT INTO attempt_output (task_id, lease_epoch, seq, stream, text, at)
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
            )
            .bind(task_id.0)
            .bind(lease.epoch)
            .bind(line.seq)
            .bind(line.source.as_str())
            .bind(&line.text)
            .bind(line.at)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
            if added == 1 {
                bytes += size;
                stored = true;
            }
        }

        let activity = request.activity;
        sqlx::query(
            "INSERT INTO attempt_activity
                 (task_id, lease_epoch, agent_id, phase, round, input_tokens, output_tokens,
                  output_bytes, truncated, last_output_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, CASE WHEN $10 THEN now() END)
             ON CONFLICT (task_id, lease_epoch) DO UPDATE SET
                 phase = EXCLUDED.phase,
                 round = EXCLUDED.round,
                 input_tokens = EXCLUDED.input_tokens,
                 output_tokens = EXCLUDED.output_tokens,
                 output_bytes = EXCLUDED.output_bytes,
                 truncated = EXCLUDED.truncated,
                 last_output_at =
                     COALESCE(EXCLUDED.last_output_at, attempt_activity.last_output_at),
                 updated_at = now()",
        )
        .bind(task_id.0)
        .bind(lease.epoch)
        .bind(agent.agent_id.0)
        .bind(activity.phase.as_str())
        .bind(i32::try_from(activity.round).unwrap_or(i32::MAX))
        .bind(i64::try_from(activity.input_tokens).unwrap_or(i64::MAX))
        .bind(i64::try_from(activity.output_tokens).unwrap_or(i64::MAX))
        .bind(bytes)
        .bind(truncated)
        .bind(stored)
        .execute(&mut *transaction)
        .await?;
        if !request.delivered.is_empty() {
            sqlx::query(
                "UPDATE attempt_messages SET delivered_at = now()
                 WHERE id = ANY($1) AND task_id = $2 AND lease_epoch = $3
                   AND delivered_at IS NULL",
            )
            .bind(&request.delivered)
            .bind(task_id.0)
            .bind(lease.epoch)
            .execute(&mut *transaction)
            .await?;
        }
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(ATTEMPTS_CHANNEL)
            .bind(task_id.0.to_string())
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(ReportAttemptResponse { truncated })
    }

    /// Up to `limit` output lines of an attempt after line `after`.
    pub async fn list_attempt_output(
        &self,
        task_id: TaskId,
        lease_epoch: i64,
        after: i64,
        limit: u32,
    ) -> Result<AttemptOutputPage, StorageError> {
        let mut transaction = self.begin_read().await?;
        let rows: Vec<(i64, String, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT seq, stream, text, at FROM attempt_output
             WHERE task_id = $1 AND lease_epoch = $2 AND seq > $3
             ORDER BY seq LIMIT $4",
        )
        .bind(task_id.0)
        .bind(lease_epoch)
        .bind(after)
        .bind(i64::from(limit.clamp(1, MAX_OUTPUT_PAGE)))
        .fetch_all(&mut *transaction)
        .await?;
        let lines = rows
            .into_iter()
            .map(|(seq, source, text, at)| {
                Ok(OutputLine {
                    seq,
                    source: OutputSource::parse(&source).ok_or(StorageError::InvalidAttempt)?,
                    text,
                    at,
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        let next = lines.last().map_or(after, |line| line.seq);
        Ok(AttemptOutputPage {
            lease_epoch,
            lines,
            next,
        })
    }

    /// The lease epoch of the latest attempt of `task_id` that reported.
    pub async fn latest_attempt_epoch(&self, task_id: TaskId) -> Result<Option<i64>, StorageError> {
        let mut transaction = self.begin_read().await?;
        Ok(
            sqlx::query_scalar("SELECT max(lease_epoch) FROM attempt_activity WHERE task_id = $1")
                .bind(task_id.0)
                .fetch_one(&mut *transaction)
                .await?,
        )
    }

    /// Listens for reports on a connection of its own, like
    /// [`Store::listen_for_commits`].
    pub async fn listen_for_attempts(&self) -> Result<AttemptListener, StorageError> {
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy_with(self.pool.connect_options().as_ref().clone());
        let mut listener = PgListener::connect_with(&pool).await?;
        listener.listen(ATTEMPTS_CHANNEL).await?;
        Ok(AttemptListener {
            listener,
            store: self.pool.clone(),
        })
    }

    /// What attempts reported within `within`, newest first: all of them, or
    /// those of the projects `owner` owns.
    pub async fn list_live_attempts(
        &self,
        owner: Option<UserId>,
        within: Duration,
    ) -> Result<Vec<AttemptActivity>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let rows: Vec<ActivityRow> = sqlx::query_as(&format!(
            "SELECT {ACTIVITY_COLUMNS} FROM {ACTIVITY_FROM}
             WHERE activity.updated_at > now() - make_interval(secs => $1)
               AND ($2::uuid IS NULL OR project.user_id = $2)
             ORDER BY activity.updated_at DESC LIMIT 500"
        ))
        .bind(within.as_secs_f64())
        .bind(owner.map(|user| user.0))
        .fetch_all(&mut *transaction)
        .await?;
        rows.into_iter().map(ActivityRow::into_activity).collect()
    }

    /// Whether `user` owns the project of `task_id`.
    pub async fn owns_task_project(
        &self,
        user: UserId,
        task_id: TaskId,
    ) -> Result<bool, StorageError> {
        let mut transaction = self.begin_read().await?;
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(
                 SELECT 1 FROM tasks task
                 JOIN repositories repository ON repository.id = task.repository_id
                 JOIN projects project ON project.id = repository.project_id
                 WHERE task.id = $1 AND project.user_id = $2
             )",
        )
        .bind(task_id.0)
        .bind(user.0)
        .fetch_one(&mut *transaction)
        .await?)
    }

    /// Deletes output and activity received more than `retention` ago, and
    /// returns how many lines it deleted.
    pub async fn prune_attempts(&self, retention: Duration) -> Result<u64, StorageError> {
        let mut transaction = self.begin_change("attempts.prune").await?;
        let lines = sqlx::query(
            "DELETE FROM attempt_output WHERE received_at <= now() - make_interval(secs => $1)",
        )
        .bind(retention.as_secs_f64())
        .execute(&mut *transaction)
        .await?
        .rows_affected();
        sqlx::query(
            "DELETE FROM attempt_activity WHERE updated_at <= now() - make_interval(secs => $1)",
        )
        .bind(retention.as_secs_f64())
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(lines)
    }
}
