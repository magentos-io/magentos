//! What people decide about an attempt in flight: pause, gates, an edited
//! loop. The runner reads it from its signals and applies it at module
//! boundaries.

use magentos_contracts::{AttemptControl, ControlCommand, ControlRequest, TaskId, UserId};
use magentos_domain::loop_def::{self, Gate, Loop};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    StorageError, Store,
    command::{Audited, Executed, NewEvent, request_hash},
    current_lease, database_now, verify_lease_epoch,
};

const CONTROL_SCOPE: &str = "attempts.control";

type ControlRow = (
    bool,
    Vec<String>,
    Vec<String>,
    Option<Json<serde_json::Value>>,
    i64,
);

impl Store {
    /// Applies a command to the attempt `request` names. Refused when its
    /// lease is not the task's current, live one, or when the command does not
    /// fit the loop the attempt runs.
    pub async fn control_attempt(
        &self,
        task_id: TaskId,
        request: ControlRequest,
        actor: Option<UserId>,
        idempotency_key: &str,
    ) -> Result<AttemptControl, StorageError> {
        let hash = request_hash(CONTROL_SCOPE, &(task_id, &request))?;
        self.run_command(
            CONTROL_SCOPE,
            idempotency_key,
            &hash,
            200,
            async |transaction| {
                let lease = current_lease(transaction, task_id).await?;
                let lease = verify_lease_epoch(lease, request.lease_epoch)?;
                if lease.expires_at <= database_now(transaction).await? {
                    return Err(StorageError::LeaseExpired);
                }
                let pinned: Option<Json<serde_json::Value>> = sqlx::query_scalar(
                    "SELECT loop FROM attempt_loops WHERE task_id = $1 AND lease_epoch = $2",
                )
                .bind(task_id.0)
                .bind(lease.epoch)
                .fetch_optional(&mut **transaction)
                .await?;
                let pinned = pinned
                    .map(|document| document.0)
                    .unwrap_or_else(|| Loop::standard(1, true).to_document());
                sqlx::query(
                    "INSERT INTO attempt_controls (task_id, lease_epoch) VALUES ($1, $2)
                     ON CONFLICT DO NOTHING",
                )
                .bind(task_id.0)
                .bind(lease.epoch)
                .execute(&mut **transaction)
                .await?;
                let (mut paused, mut approved, mut rejected, edited, revision): ControlRow =
                    sqlx::query_as(
                        "SELECT paused, approved, rejected, edited_loop, revision
                         FROM attempt_controls WHERE task_id = $1 AND lease_epoch = $2
                         FOR UPDATE",
                    )
                    .bind(task_id.0)
                    .bind(lease.epoch)
                    .fetch_one(&mut **transaction)
                    .await?;
                let mut edited = edited.map(|document| document.0);
                let gated = |document: &serde_json::Value, module: &str| {
                    Loop::from_document(document).is_some_and(|def| {
                        def.modules.iter().any(|candidate| {
                            candidate.id == module && candidate.gate == Gate::Approval
                        })
                    })
                };
                match &request.command {
                    ControlCommand::Pause => paused = true,
                    ControlCommand::Resume => paused = false,
                    ControlCommand::Approve { module } | ControlCommand::Reject { module } => {
                        if !gated(edited.as_ref().unwrap_or(&pinned), module) {
                            return Err(StorageError::DocumentRefused(format!(
                                "module `{module}` has no gate in the loop the attempt runs"
                            )));
                        }
                        let approve = matches!(request.command, ControlCommand::Approve { .. });
                        approved.retain(|name| name != module);
                        rejected.retain(|name| name != module);
                        if approve {
                            approved.push(module.clone());
                        } else {
                            rejected.push(module.clone());
                        }
                    }
                    ControlCommand::EditLoop { document } => {
                        loop_def::check_edit(&pinned, document)
                            .map_err(StorageError::DocumentRefused)?;
                        edited = Some(document.clone());
                    }
                }
                sqlx::query(
                    "UPDATE attempt_controls
                     SET paused = $3, approved = $4, rejected = $5, edited_loop = $6,
                         revision = revision + 1, updated_at = now()
                     WHERE task_id = $1 AND lease_epoch = $2",
                )
                .bind(task_id.0)
                .bind(lease.epoch)
                .bind(paused)
                .bind(&approved)
                .bind(&rejected)
                .bind(edited.as_ref().map(Json))
                .execute(&mut **transaction)
                .await?;
                let response = AttemptControl {
                    task_id,
                    lease_epoch: lease.epoch,
                    paused,
                    approved,
                    rejected,
                    edited_loop: edited,
                    revision: revision + 1,
                };
                let event_type = match request.command {
                    ControlCommand::EditLoop { .. } => "io.magentos.task.loop_changed.v1",
                    _ => "io.magentos.task.attempt_controlled.v1",
                };
                let event = NewEvent::new(
                    "task",
                    task_id.0,
                    event_type,
                    &Audited::new(actor, &(&request, &response)),
                )?;
                Ok(Executed {
                    response,
                    events: vec![event],
                })
            },
        )
        .await
    }

    /// What was decided about the attempts under `leases`, as signals carry it.
    pub(crate) async fn controls_of(
        &self,
        holder: Uuid,
    ) -> Result<Vec<AttemptControl>, StorageError> {
        let rows: Vec<(
            Uuid,
            i64,
            bool,
            Vec<String>,
            Vec<String>,
            Option<Json<serde_json::Value>>,
            i64,
        )> = sqlx::query_as(
            "SELECT control.task_id, control.lease_epoch, control.paused, control.approved,
                        control.rejected, control.edited_loop, control.revision
                 FROM attempt_controls control
                 JOIN leases lease
                     ON lease.resource_type = $1 AND lease.resource_id = control.task_id
                    AND lease.epoch = control.lease_epoch
                 WHERE lease.holder_id = $2 AND lease.ended_at IS NULL AND lease.expires_at > now()
                 ORDER BY control.task_id",
        )
        .bind(crate::TASK_LEASE_RESOURCE_TYPE)
        .bind(holder)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(
                |(task, lease_epoch, paused, approved, rejected, edited, revision)| {
                    AttemptControl {
                        task_id: TaskId(task),
                        lease_epoch,
                        paused,
                        approved,
                        rejected,
                        edited_loop: edited.map(|document| document.0),
                        revision,
                    }
                },
            )
            .collect())
    }
}
