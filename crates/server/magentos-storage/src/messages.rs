//! Messages people send to the agent working on an attempt.

use chrono::{DateTime, Utc};
use magentos_contracts::{
    AttemptMessage, MessageState, SendMessageRequest, TaskId, UserId, validate_send_message,
};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    StorageError, Store, TASK_LEASE_RESOURCE_TYPE,
    command::{Audited, Executed, NewEvent, request_hash},
    current_lease, database_now, verify_lease_epoch,
};

const MESSAGE_SEND_SCOPE: &str = "attempts.send_message";

#[derive(FromRow)]
struct MessageRow {
    id: Uuid,
    task_id: Uuid,
    lease_epoch: i64,
    author_id: Option<Uuid>,
    body: String,
    created_at: DateTime<Utc>,
    delivered_at: Option<DateTime<Utc>>,
    live: bool,
}

impl From<MessageRow> for AttemptMessage {
    fn from(row: MessageRow) -> Self {
        Self {
            id: row.id,
            task_id: TaskId(row.task_id),
            lease_epoch: row.lease_epoch,
            author_id: row.author_id.map(UserId),
            body: row.body,
            created_at: row.created_at,
            state: match row.delivered_at {
                Some(_) => MessageState::Delivered,
                None if row.live => MessageState::Queued,
                None => MessageState::Undelivered,
            },
        }
    }
}

impl Store {
    /// Queues a message for the agent holding the lease `request` names.
    /// Refused when that lease is not the task's current, live one.
    pub async fn send_attempt_message(
        &self,
        task_id: TaskId,
        request: SendMessageRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AttemptMessage, StorageError> {
        validate_send_message(&request).map_err(StorageError::InvalidRequest)?;
        let hash = request_hash(MESSAGE_SEND_SCOPE, &(task_id, &request))?;
        self.run_command(
            MESSAGE_SEND_SCOPE,
            idempotency_key,
            &hash,
            201,
            async |transaction| {
                let lease = current_lease(transaction, task_id).await?;
                let lease = verify_lease_epoch(lease, request.lease_epoch)?;
                if lease.expires_at <= database_now(transaction).await? {
                    // A lease that was given back or closed is not one that
                    // lapsed: say so, as the person's next step differs.
                    let ending: Option<String> = sqlx::query_scalar(
                        "SELECT ending FROM leases WHERE resource_type = $1 AND resource_id = $2",
                    )
                    .bind(crate::TASK_LEASE_RESOURCE_TYPE)
                    .bind(task_id.0)
                    .fetch_one(&mut **transaction)
                    .await?;
                    return Err(match ending.as_deref() {
                        None | Some("expired") => StorageError::LeaseExpired,
                        Some(_) => StorageError::LeaseEnded,
                    });
                }
                let row: MessageRow = sqlx::query_as(
                    "INSERT INTO attempt_messages (id, task_id, lease_epoch, author_id, body)
                     VALUES ($1, $2, $3, $4, $5)
                     RETURNING id, task_id, lease_epoch, author_id, body, created_at,
                               delivered_at, TRUE AS live",
                )
                .bind(Uuid::new_v4())
                .bind(task_id.0)
                .bind(lease.epoch)
                .bind(actor.map(|user| user.0))
                .bind(&request.body)
                .fetch_one(&mut **transaction)
                .await?;
                let response = AttemptMessage::from(row);
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    "io.magentos.task.message_sent.v1",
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

    /// The latest messages sent to a task's attempts, oldest first.
    pub async fn list_attempt_messages(
        &self,
        task_id: TaskId,
    ) -> Result<Vec<AttemptMessage>, StorageError> {
        let mut transaction = self.begin_read().await?;
        let rows: Vec<MessageRow> = sqlx::query_as(
            "SELECT * FROM (
                 SELECT message.id, message.task_id, message.lease_epoch, message.author_id,
                        message.body, message.created_at, message.delivered_at,
                        COALESCE(lease.epoch = message.lease_epoch AND lease.ended_at IS NULL
                                 AND lease.expires_at > now(), FALSE) AS live
                 FROM attempt_messages message
                 LEFT JOIN leases lease
                     ON lease.resource_type = $1 AND lease.resource_id = message.task_id
                 WHERE message.task_id = $2
                 ORDER BY message.created_at DESC LIMIT 100
             ) AS latest ORDER BY created_at",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(task_id.0)
        .fetch_all(&mut *transaction)
        .await?;
        Ok(rows.into_iter().map(AttemptMessage::from).collect())
    }
}
