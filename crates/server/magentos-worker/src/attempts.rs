//! Deletes the output and activity of attempts past their retention
//! (docs/adr/0007).

use std::time::Duration;

use magentos_storage::Store;
use tokio::{sync::watch, time::sleep};

/// How often old rows are looked for.
const INTERVAL: Duration = Duration::from_secs(3600);

/// Deletes what is older than `retention`, now and then every hour, until
/// `shutdown` turns `true`. A database failure is logged and retried at the
/// next hour.
pub async fn prune_attempts(
    store: Store,
    retention: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    while !*shutdown.borrow() {
        match store.prune_attempts(retention).await {
            Ok(0) => {}
            Ok(lines) => tracing::info!(lines, "deleted old attempt output"),
            Err(error) => tracing::warn!(%error, "cannot delete old attempt output"),
        }
        tokio::select! {
            () = sleep(INTERVAL) => {}
            changed = shutdown.changed() => {
                // A dropped sender can no longer say stop: stop now.
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}
