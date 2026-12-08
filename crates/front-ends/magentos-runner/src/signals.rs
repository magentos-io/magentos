//! What the server tells the session without being asked: a lost lease, new
//! work, or a drain (docs/RUNNER.md, "Signals").
//!
//! Signals only wake the session sooner. Renewals and polls go on as before,
//! so a deployment without them, or a broken stream, changes nothing but how
//! fast the session notices.

use std::time::Duration;

use magentos_client::{ApiClient, StreamItem};
use magentos_contracts::{AgentSignals, HeldLease};
use tokio::{sync::watch, task::JoinHandle};

/// Pause before connecting again after the stream could not be opened.
const RETRY: Duration = Duration::from_secs(30);

/// One agent's signal stream, followed in the background until dropped.
pub struct Signals {
    latest: watch::Receiver<AgentSignals>,
    follower: Option<JoinHandle<()>>,
}

impl Signals {
    /// Follows the signals of the agent `api` acts as.
    pub fn follow(api: ApiClient) -> Self {
        let (sender, latest) = watch::channel(AgentSignals::default());
        let follower = Some(tokio::spawn(follow(api, sender)));
        Self { latest, follower }
    }

    /// The latest signals, and their changes.
    pub fn subscribe(&self) -> watch::Receiver<AgentSignals> {
        self.latest.clone()
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        if let Some(follower) = &self.follower {
            follower.abort();
        }
    }
}

async fn follow(api: ApiClient, sender: watch::Sender<AgentSignals>) {
    loop {
        let mut stream = api.agent_signals_stream();
        let error = loop {
            match stream.next().await {
                Ok(StreamItem::Commit(event)) => {
                    // An unreadable event is a newer API's: skip it.
                    if let Ok(signals) = serde_json::from_str(&event.data) {
                        sender.send_if_modified(|latest| {
                            let changed = *latest != signals;
                            *latest = signals;
                            changed
                        });
                    }
                }
                Ok(_) => {}
                Err(error) => break error,
            }
        };
        // An API without signals: polling is all there is.
        if error.http_status == Some(404) {
            return;
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// Watches one lease in the signals: gone means it was listed, then was not.
#[derive(Debug, Default)]
pub struct LeaseWatch {
    seen: bool,
}

impl LeaseWatch {
    /// Whether `signals` says `lease`, once listed, is gone.
    pub fn gone(&mut self, signals: &AgentSignals, lease: HeldLease) -> bool {
        // A snapshot older than the claim does not list the lease yet.
        let listed = signals.held.contains(&lease);
        let gone = self.seen && !listed;
        self.seen = listed;
        gone
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::TaskId;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn a_lease_is_gone_only_after_it_was_listed() {
        let lease = HeldLease {
            task_id: TaskId(Uuid::new_v4()),
            lease_epoch: 2,
        };
        let with = AgentSignals {
            held: vec![lease],
            ..AgentSignals::default()
        };
        let without = AgentSignals::default();
        let mut watch = LeaseWatch::default();

        assert!(!watch.gone(&without, lease));
        assert!(!watch.gone(&with, lease));
        assert!(watch.gone(&without, lease));
        assert!(!watch.gone(&without, lease), "said once");
    }
}
