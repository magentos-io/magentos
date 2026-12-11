//! `fact_attempt`: one row per lease, from its claim to its first ending.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use magentos_contracts::{
    EventEnvelope, RequeueCause, TASK_CHANGE_PROPOSED, TASK_CLAIMED, TASK_COMPLETED, TASK_FAILED,
    TASK_LEASE_EXPIRED, TASK_LEASE_RENEWED, TASK_RELEASED, TASK_REQUEUED, TaskChangeEnded,
    TaskChangeProposed, TaskClaimed, TaskLeaseExpired, TaskLeaseRenewed, TaskReleased,
    TaskRequeued,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::payload;
use crate::projection::{Projection, ProjectionError};

/// Keeps `fact_attempt`.
pub struct Attempts;

/// How an attempt ended.
#[derive(Clone, Copy)]
enum Outcome {
    Released,
    Expired,
    Integrated,
    NotIntegrated,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Released => "released",
            Self::Expired => "expired",
            Self::Integrated => "integrated",
            Self::NotIntegrated => "not_integrated",
        }
    }
}

/// Which attempt an ending names.
enum Lease {
    Epoch(Uuid, i64),
    /// An ending recorded before endings named their lease: found by its change.
    Change(Uuid),
}

#[async_trait]
impl Projection for Attempts {
    fn name(&self) -> &'static str {
        "attempts"
    }

    fn version(&self) -> i32 {
        // 2: records requeues, for the queue. 3: records lease renewals.
        3
    }

    fn reads(&self, event_type: &str) -> bool {
        matches!(
            event_type,
            TASK_CLAIMED
                | TASK_LEASE_RENEWED
                | TASK_RELEASED
                | TASK_LEASE_EXPIRED
                | TASK_CHANGE_PROPOSED
                | TASK_COMPLETED
                | TASK_FAILED
                | TASK_REQUEUED
        )
    }

    async fn apply(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        event: &EventEnvelope,
    ) -> Result<(), ProjectionError> {
        match event.event_type.as_str() {
            TASK_CLAIMED => {
                let claimed: TaskClaimed = payload(event)?;
                sqlx::query(
                    "INSERT INTO fact_attempt
                         (task_id, lease_epoch, project_id, repository_id, agent_id, harness,
                          model, attempt, claimed_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                     ON CONFLICT (task_id, lease_epoch) DO UPDATE
                     SET project_id = EXCLUDED.project_id, repository_id = EXCLUDED.repository_id,
                         agent_id = EXCLUDED.agent_id, harness = EXCLUDED.harness,
                         model = EXCLUDED.model, attempt = EXCLUDED.attempt,
                         claimed_at = EXCLUDED.claimed_at",
                )
                .bind(claimed.task_id.0)
                .bind(claimed.lease_epoch)
                .bind(claimed.project_id.map(|id| id.0))
                .bind(claimed.repository_id.map(|id| id.0))
                .bind(claimed.agent_id.0)
                .bind(claimed.harness)
                .bind(claimed.model)
                .bind(
                    claimed
                        .attempt
                        .and_then(|attempt| i32::try_from(attempt).ok()),
                )
                .bind(event.time)
                .execute(&mut **transaction)
                .await?;
            }
            TASK_LEASE_RENEWED => {
                let renewed: TaskLeaseRenewed = payload(event)?;
                // Renewals arrive in any order: the newest counts.
                sqlx::query(
                    "INSERT INTO fact_attempt_renewal (task_id, lease_epoch, renewed_at, expires_at)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT (task_id, lease_epoch) DO UPDATE
                     SET renewed_at = EXCLUDED.renewed_at, expires_at = EXCLUDED.expires_at
                     WHERE fact_attempt_renewal.renewed_at < EXCLUDED.renewed_at",
                )
                .bind(renewed.task_id.0)
                .bind(renewed.lease_epoch)
                .bind(event.time)
                .bind(renewed.expires_at)
                .execute(&mut **transaction)
                .await?;
            }
            TASK_CHANGE_PROPOSED => {
                let proposed: TaskChangeProposed = payload(event)?;
                sqlx::query(
                    "INSERT INTO fact_attempt (task_id, lease_epoch, agent_id, proposed_at, change_id)
                     VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (task_id, lease_epoch) DO UPDATE
                     SET agent_id = COALESCE(fact_attempt.agent_id, EXCLUDED.agent_id),
                         proposed_at = EXCLUDED.proposed_at, change_id = EXCLUDED.change_id",
                )
                .bind(proposed.task_id.0)
                .bind(proposed.lease_epoch)
                .bind(proposed.agent_id.0)
                .bind(event.time)
                .bind(proposed.change_id.0)
                .execute(&mut **transaction)
                .await?;
            }
            TASK_RELEASED => {
                let released: TaskReleased = payload(event)?;
                let lease = Lease::Epoch(released.task_id.0, released.lease_epoch);
                end(
                    transaction,
                    lease,
                    Ending {
                        outcome: Outcome::Released,
                        requeued: false,
                    },
                    event.time,
                    event.time,
                )
                .await?;
            }
            TASK_LEASE_EXPIRED => {
                let expired: TaskLeaseExpired = payload(event)?;
                let lease = Lease::Epoch(expired.task_id.0, expired.lease_epoch);
                end(
                    transaction,
                    lease,
                    Ending {
                        outcome: Outcome::Expired,
                        requeued: false,
                    },
                    expired.expired_at,
                    event.time,
                )
                .await?;
            }
            TASK_COMPLETED | TASK_FAILED => {
                let ended: TaskChangeEnded = payload(event)?;
                let outcome = if event.event_type == TASK_COMPLETED {
                    Outcome::Integrated
                } else {
                    Outcome::NotIntegrated
                };
                let lease = match ended.lease_epoch {
                    Some(epoch) => Lease::Epoch(ended.task_id.0, epoch),
                    None => Lease::Change(ended.change_id.0),
                };
                end(
                    transaction,
                    lease,
                    Ending {
                        outcome,
                        requeued: false,
                    },
                    event.time,
                    event.time,
                )
                .await?;
            }
            _ => {
                let requeued: TaskRequeued = payload(event)?;
                match requeued.cause {
                    // The change ended and the task waits for a claim again.
                    RequeueCause::Change {
                        change_id,
                        lease_epoch,
                        ..
                    } => {
                        let lease = match lease_epoch {
                            Some(epoch) => Lease::Epoch(requeued.task_id.0, epoch),
                            None => Lease::Change(change_id.0),
                        };
                        let ending = Ending {
                            outcome: Outcome::NotIntegrated,
                            requeued: true,
                        };
                        end(transaction, lease, ending, event.time, event.time).await?;
                    }
                    // An operator's requeue ends no attempt; the task waits
                    // from then on.
                    RequeueCause::Operator { .. } => {
                        sqlx::query(
                            "INSERT INTO fact_task_requeue (task_id, requeued_at) VALUES ($1, $2)
                             ON CONFLICT DO NOTHING",
                        )
                        .bind(requeued.task_id.0)
                        .bind(event.time)
                        .execute(&mut **transaction)
                        .await?;
                    }
                }
            }
        }
        Ok(())
    }

    async fn reset(&self, transaction: &mut Transaction<'_, Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query("TRUNCATE fact_attempt, fact_task_requeue, fact_attempt_renewal")
            .execute(&mut **transaction)
            .await
            .map(|_| ())
    }
}

/// How an attempt ended, and whether its task went back to the queue.
#[derive(Clone, Copy)]
struct Ending {
    outcome: Outcome,
    requeued: bool,
}

/// Records how an attempt ended, unless an ending recorded earlier counts.
async fn end(
    transaction: &mut Transaction<'_, Postgres>,
    lease: Lease,
    ending: Ending,
    ended_at: DateTime<Utc>,
    recorded_at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    match lease {
        // The first ending counts: a later one leaves it as it is.
        Lease::Epoch(task_id, epoch) => sqlx::query(
            "INSERT INTO fact_attempt
                 (task_id, lease_epoch, ended_at, outcome, requeued, outcome_event_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (task_id, lease_epoch) DO UPDATE
             SET ended_at = EXCLUDED.ended_at, outcome = EXCLUDED.outcome,
                 requeued = EXCLUDED.requeued, outcome_event_at = EXCLUDED.outcome_event_at
             WHERE fact_attempt.outcome_event_at IS NULL
                OR fact_attempt.outcome_event_at > EXCLUDED.outcome_event_at",
        )
        .bind(task_id)
        .bind(epoch),
        // Found only once its proposal is recorded: such old endings are not
        // replayed in order, which only events recorded before endings named
        // their lease need.
        Lease::Change(change_id) => sqlx::query(
            "UPDATE fact_attempt
             SET ended_at = $2, outcome = $3, requeued = $4, outcome_event_at = $5
             WHERE change_id = $1 AND (outcome_event_at IS NULL OR outcome_event_at > $5)",
        )
        .bind(change_id),
    }
    .bind(ended_at)
    .bind(ending.outcome.as_str())
    .bind(ending.requeued)
    .bind(recorded_at)
    .execute(&mut **transaction)
    .await
    .map(|_| ())
}
