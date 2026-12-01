//! Leases that ended by lapsing: their holder stopped renewing, and nothing
//! else recorded the end of the attempt.

use magentos_contracts::TaskId;
use magentos_domain::TaskStatus;
use uuid::Uuid;

use crate::{StorageError, Store, TASK_LEASE_RESOURCE_TYPE, current_lease, record_lapse};

impl Store {
    /// Records up to `limit` lapsed leases of tasks still held (claimed or
    /// running) as
    /// `io.magentos.task.lease_expired.v1`, and returns how many it recorded.
    ///
    /// A claim that takes a task over records the lapse too; whichever comes
    /// first records it, once. Tasks another transaction holds are skipped and
    /// left to the next sweep, so concurrent sweeps never wait on each other
    /// or on a claim.
    pub async fn record_lapsed_leases(&self, limit: u32) -> Result<usize, StorageError> {
        let mut transaction = self.begin_change("tasks.record_lapses").await?;
        let tasks: Vec<Uuid> = sqlx::query_scalar(
            "SELECT task.id FROM leases lease
             JOIN tasks task ON task.id = lease.resource_id
             WHERE lease.resource_type = $1 AND lease.ended_at IS NULL
               AND lease.expires_at <= now() AND task.status = ANY($2)
             ORDER BY lease.expires_at
             LIMIT $3
             FOR UPDATE OF task SKIP LOCKED",
        )
        .bind(TASK_LEASE_RESOURCE_TYPE)
        .bind(
            TaskStatus::held()
                .iter()
                .map(|status| status.as_str())
                .collect::<Vec<_>>(),
        )
        .bind(i64::from(limit))
        .fetch_all(&mut *transaction)
        .await?;

        let mut recorded = 0;
        for task_id in tasks.into_iter().map(TaskId) {
            if let Some(lease) = current_lease(&mut transaction, task_id).await?
                && record_lapse(&mut transaction, task_id, &lease).await?
            {
                recorded += 1;
            }
        }
        transaction.commit().await?;
        Ok(recorded)
    }
}
