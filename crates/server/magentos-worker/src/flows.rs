//! Advances the flow runs whose step ended, so a flow goes on whichever path
//! finished its task.

use std::time::Duration;

use magentos_storage::Store;
use tokio::{sync::watch, time::sleep};

/// Runs advanced per pass.
const BATCH: u32 = 50;

/// Advances flow runs every `interval` until `shutdown` turns `true`. A
/// database failure is logged and retried at the next interval. Every process
/// may run it: runs another transaction holds are skipped.
pub async fn sweep_flows(store: Store, interval: Duration, mut shutdown: watch::Receiver<bool>) {
    while !*shutdown.borrow() {
        match store.advance_flows(BATCH).await {
            Ok(moved) if moved > 0 => tracing::info!(moved, "advanced flow runs"),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "cannot advance flow runs"),
        }
        tokio::select! {
            () = sleep(interval) => {}
            changed = shutdown.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}
