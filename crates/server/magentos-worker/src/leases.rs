//! Records the leases that lapsed, so every attempt ends with an event even
//! when nobody claims its task again.

use std::time::Duration;

use magentos_storage::Store;
use tokio::{sync::watch, time::sleep};

/// Lapsed leases recorded per transaction.
const BATCH: u32 = 100;

/// Records lapsed leases every `interval` until `shutdown` turns `true`.
///
/// A full batch is followed at once by the next, so a backlog drains without
/// waiting. A database failure is logged and retried at the next interval.
/// Every process may run it: concurrent sweeps skip each other's tasks.
pub async fn sweep_lapsed_leases(
    store: Store,
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    while !*shutdown.borrow() {
        let pause = match store.record_lapsed_leases(BATCH).await {
            Ok(recorded) => {
                if recorded > 0 {
                    tracing::info!(recorded, "recorded lapsed leases");
                }
                if recorded == BATCH as usize {
                    continue;
                }
                interval
            }
            Err(error) => {
                tracing::warn!(%error, "cannot record lapsed leases");
                interval
            }
        };
        tokio::select! {
            () = sleep(pause) => {}
            changed = shutdown.changed() => {
                // A dropped sender can no longer say stop: stop now.
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}
