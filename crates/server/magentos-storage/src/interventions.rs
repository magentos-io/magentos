//! The operator stepping in: requeuing a stopped task, sending a dead letter
//! back to the worker, and the report of how often the operator stepped in
//! for each change that landed.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use magentos_contracts::{
    DeadLetterResponse, InterventionCount, InterventionDay, InterventionReportResponse, Mrn,
    RequeueCause, RequeueTaskRequest, TASK_REQUEUED, TaskId, TaskRequeued, TaskResponse, UserId,
    validate_requeue_task,
};
use magentos_domain::TaskStatus;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE, TaskRow,
    command::{Audited, Executed, NewEvent, request_hash},
    count, lock_task,
};

const TASK_REQUEUE_SCOPE: &str = "tasks.requeue";
const DELIVERY_RETRY_SCOPE: &str = "deliveries.retry";
/// Operations that count as an intervention when the operator runs them:
/// stepping in where the agents and the worker should have got on alone.
/// The same ones the operation catalog marks.
pub const INTERVENTIONS: [&str; 4] = [
    "tasks.release",
    "tasks.requeue",
    "changes.approve",
    "changes.reject",
];
/// Most dead letters one listing returns.
const DEAD_LETTER_LIMIT: i64 = 200;

#[derive(FromRow)]
struct DeadLetterRow {
    id: Uuid,
    destination: String,
    event_type: String,
    aggregate_type: String,
    aggregate_id: Uuid,
    attempts: i32,
    last_error: Option<String>,
    dead_lettered_at: DateTime<Utc>,
}

impl From<DeadLetterRow> for DeadLetterResponse {
    fn from(row: DeadLetterRow) -> Self {
        Self {
            id: row.id,
            mrn: Mrn::new("delivery", row.id),
            destination: row.destination,
            event_type: row.event_type,
            aggregate_type: row.aggregate_type,
            aggregate_id: row.aggregate_id,
            attempts: count(row.attempts),
            last_error: row.last_error,
            dead_lettered_at: row.dead_lettered_at,
        }
    }
}

const DEAD_LETTER_COLUMNS: &str = "outbox.id, outbox.destination, event.event_type,
    event.aggregate_type, event.aggregate_id, outbox.attempts, outbox.last_error,
    outbox.dead_lettered_at";

impl Store {
    /// Sends a failed or blocked task back to `ready` with
    /// `extra_attempts` more claims than it used.
    pub async fn requeue_task(
        &self,
        task_id: TaskId,
        request: RequeueTaskRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<TaskResponse, StorageError> {
        validate_requeue_task(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(TASK_REQUEUE_SCOPE, &(task_id, &request, actor))?;
        self.run_command(
            TASK_REQUEUE_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let task = lock_task(transaction, task_id).await?;
                if !task.status.can_requeue() {
                    return Err(StorageError::TaskNotRequeueable);
                }
                // A lease left over from the last attempt must not hold the
                // task back: the next claim starts a new epoch.
                sqlx::query(
                    "UPDATE leases SET expires_at = LEAST(expires_at, now()),
                         ended_at = COALESCE(ended_at, now()),
                         ending = COALESCE(ending, 'requeued')
                     WHERE resource_type = $1 AND resource_id = $2",
                )
                .bind(TASK_LEASE_RESOURCE_TYPE)
                .bind(task_id.0)
                .execute(&mut **transaction)
                .await?;
                let row = sqlx::query_as::<_, TaskRow>(
                    "UPDATE tasks
                     SET status = $2, version = version + 1,
                         max_attempts = attempts + $3
                     WHERE id = $1
                     RETURNING id, repository_id, title, base_sha, status, version, created_at,
                               attempts, max_attempts, description, priority,
                               assigned_agent_id, kind, parent_task_id",
                )
                .bind(task_id.0)
                .bind(TaskStatus::Ready.as_str())
                .bind(i32::try_from(request.extra_attempts).unwrap_or(i32::MAX))
                .fetch_one(&mut **transaction)
                .await?;
                let response = TaskResponse::from(row);
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    TASK_REQUEUED,
                    &TaskRequeued {
                        task_id,
                        cause: RequeueCause::Operator {
                            actor,
                            from: task.status.as_str().to_owned(),
                            attempts: response.attempts,
                            max_attempts: response.max_attempts,
                        },
                    },
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// How often the operator stepped in, day by day over the last `days`
    /// days in UTC, today included, against the changes merged.
    pub async fn intervention_report(
        &self,
        days: u32,
    ) -> Result<InterventionReportResponse, StorageError> {
        let today = Utc::now().date_naive();
        let since = today - Duration::days(i64::from(days.max(1)) - 1);
        let start = since.and_hms_opt(0, 0, 0).unwrap_or_default().and_utc();
        // One intervention is one transaction, whatever rows it touched.
        let stepped_in: Vec<(NaiveDate, String, i64)> = sqlx::query_as(
            "SELECT (min(occurred_at) AT TIME ZONE 'UTC')::date, operation, 1::bigint
             FROM change_log
             WHERE occurred_at >= $1 AND actor_kind = 'operator' AND operation = ANY($2)
             GROUP BY transaction_id, operation",
        )
        .bind(start)
        .bind(&INTERVENTIONS[..])
        .fetch_all(&self.pool)
        .await?;
        let merged: Vec<(NaiveDate, i64)> = sqlx::query_as(
            "SELECT (merged_at AT TIME ZONE 'UTC')::date, count(*)
             FROM change_integrations
             WHERE merged_at >= $1
             GROUP BY 1",
        )
        .bind(start)
        .fetch_all(&self.pool)
        .await?;

        let mut days: Vec<InterventionDay> = since
            .iter_days()
            .take_while(|date| *date <= today)
            .map(|date| InterventionDay {
                date,
                interventions: 0,
                integrated: 0,
            })
            .collect();
        let mut operations: Vec<InterventionCount> = Vec::new();
        for (date, operation, _) in &stepped_in {
            if let Some(day) = days.iter_mut().find(|day| day.date == *date) {
                day.interventions += 1;
            }
            match operations
                .iter_mut()
                .find(|count| &count.operation == operation)
            {
                Some(count) => count.count += 1,
                None => operations.push(InterventionCount {
                    operation: operation.clone(),
                    count: 1,
                }),
            }
        }
        for (date, merged) in merged {
            if let Some(day) = days.iter_mut().find(|day| day.date == date) {
                day.integrated = u32::try_from(merged).unwrap_or(u32::MAX);
            }
        }
        operations.sort_by(|a, b| b.count.cmp(&a.count).then(a.operation.cmp(&b.operation)));
        let interventions = days.iter().map(|day| day.interventions).sum::<u32>();
        let integrated = days.iter().map(|day| day.integrated).sum::<u32>();
        Ok(InterventionReportResponse {
            days,
            interventions,
            integrated,
            per_integrated: (integrated > 0)
                .then(|| f64::from(interventions) / f64::from(integrated)),
            operations,
        })
    }

    /// The deliveries the worker gave up on, newest first.
    pub async fn dead_letters(&self) -> Result<Vec<DeadLetterResponse>, StorageError> {
        let rows = sqlx::query_as::<_, DeadLetterRow>(&format!(
            "SELECT {DEAD_LETTER_COLUMNS}
             FROM outbox JOIN events event ON event.id = outbox.event_id
             WHERE outbox.dead_lettered_at IS NOT NULL
             ORDER BY outbox.dead_lettered_at DESC, outbox.id
             LIMIT $1"
        ))
        .bind(DEAD_LETTER_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Sends a dead letter back to the worker with a fresh set of attempts,
    /// once the cause of its failures is fixed. Its last error is kept until
    /// the next attempt settles it.
    pub async fn retry_dead_letter(
        &self,
        delivery_id: Uuid,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<DeadLetterResponse, StorageError> {
        let hash = request_hash(DELIVERY_RETRY_SCOPE, &(delivery_id, actor))?;
        self.run_command(
            DELIVERY_RETRY_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let row = sqlx::query_as::<_, DeadLetterRow>(&format!(
                    "WITH retried AS (
                         UPDATE outbox
                         SET attempts = 0, next_attempt_at = now()
                         WHERE id = $1 AND dead_lettered_at IS NOT NULL
                         RETURNING *
                     )
                     SELECT {}
                     FROM retried outbox JOIN events event ON event.id = outbox.event_id",
                    DEAD_LETTER_COLUMNS
                ))
                .bind(delivery_id)
                .fetch_optional(&mut **transaction)
                .await?
                .ok_or(StorageError::DeliveryNotFound)?;
                // Cleared after reading, so the answer says when it died.
                sqlx::query("UPDATE outbox SET dead_lettered_at = NULL WHERE id = $1")
                    .bind(delivery_id)
                    .execute(&mut **transaction)
                    .await?;
                let response = DeadLetterResponse::from(row);
                let event = NewEvent::new(
                    "delivery",
                    delivery_id,
                    "io.magentos.delivery.retried.v1",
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
