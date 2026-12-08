//! Live delivery of change log commits to server-sent event streams.
//!
//! One listener per process learns of new commits from PostgreSQL and wakes
//! every open stream. Each stream then reads the log after its own position,
//! so a missed or coalesced announcement delays a commit but never loses it.

use std::{convert::Infallible, future::pending, time::Duration};

use axum::response::sse::Event;
use magentos_contracts::{CHANGE_LOG_COMMITTED_EVENT, ChangeLogPosition, ChangeLogStreamQuery};
use magentos_storage::{StorageError, Store};
use tokio::sync::{mpsc, watch};
use tokio_stream::{Stream, StreamExt, wrappers::ReceiverStream};

/// Commits read per query while a stream catches up.
const BATCH_SIZE: u32 = 100;
/// Events a stream may queue for a slow client before it stops reading.
const BUFFERED_EVENTS: usize = 16;
/// How often a quiet stream reads the log anyway, in case an announcement was lost.
const REREAD_INTERVAL: Duration = Duration::from_secs(30);
/// First pause before the listener reconnects; it doubles up to the maximum.
const MIN_RECONNECT_PAUSE: Duration = Duration::from_secs(1);
const MAX_RECONNECT_PAUSE: Duration = Duration::from_secs(30);

/// Announces new commits to the change log streams of this process.
#[derive(Clone)]
pub(crate) struct ChangeFeed {
    store: Store,
    commits: watch::Receiver<ChangeLogPosition>,
    shutdown: watch::Receiver<bool>,
}

impl ChangeFeed {
    /// Starts the process's commit listener. It stops once the feed and every
    /// stream are gone; streams end when `shutdown` turns true.
    pub(crate) fn start(store: Store, shutdown: watch::Receiver<bool>) -> Self {
        let (sender, commits) = watch::channel(ChangeLogPosition::START);
        tokio::spawn(listen(store.clone(), sender));
        Self {
            store,
            commits,
            shutdown,
        }
    }

    /// Changes whenever something committed.
    pub(crate) fn commits(&self) -> watch::Receiver<ChangeLogPosition> {
        self.commits.clone()
    }

    /// Streams the commits after `after` that match `query`, one event each,
    /// then every later commit as it happens.
    pub(crate) fn follow(
        &self,
        after: ChangeLogPosition,
        query: ChangeLogStreamQuery,
    ) -> impl Stream<Item = Result<Event, Infallible>> + use<> {
        let (sender, receiver) = mpsc::channel(BUFFERED_EVENTS);
        let client = sender.clone();
        let relay = relay(
            self.store.clone(),
            self.commits.clone(),
            after,
            query,
            sender,
        );
        let shutdown = self.shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = relay => {}
                () = client.closed() => {}
                () = shutting_down(shutdown) => {}
            }
        });
        ReceiverStream::new(receiver).map(Ok)
    }
}

/// Keeps `sender` announcing commits, reconnecting after failures, until
/// nothing receives its announcements or the store is closed.
async fn listen(store: Store, sender: watch::Sender<ChangeLogPosition>) {
    let mut pause = MIN_RECONNECT_PAUSE;
    loop {
        let result = tokio::select! {
            () = sender.closed() => return,
            result = announce(&store, &sender, &mut pause) => result,
        };
        if store.is_closed() {
            return;
        }
        if let Err(error) = result {
            tracing::warn!(%error, ?pause, "the change log listener failed; reconnecting");
        }
        tokio::select! {
            () = sender.closed() => return,
            () = tokio::time::sleep(pause) => {}
        }
        pause = (pause * 2).min(MAX_RECONNECT_PAUSE);
    }
}

/// Relays commit announcements until the listener fails.
async fn announce(
    store: &Store,
    sender: &watch::Sender<ChangeLogPosition>,
    pause: &mut Duration,
) -> Result<(), StorageError> {
    let mut listener = store.listen_for_commits().await?;
    *pause = MIN_RECONNECT_PAUSE;
    // Nothing announced the commits made while no listener was connected.
    sender.send_modify(|_| {});
    loop {
        match listener.next().await? {
            Some(position) => {
                sender.send_if_modified(|latest| {
                    let newer = position > *latest;
                    if newer {
                        *latest = position;
                    }
                    newer
                });
            }
            // The connection dropped and is coming back; announcements made
            // meanwhile are lost, so wake every stream to read the log.
            None => sender.send_modify(|_| {}),
        }
    }
}

/// Sends every commit after `after`, then waits for announcements and sends
/// the new ones. Returns when the client leaves or the log cannot be read.
async fn relay(
    store: Store,
    mut commits: watch::Receiver<ChangeLogPosition>,
    mut after: ChangeLogPosition,
    query: ChangeLogStreamQuery,
    sender: mpsc::Sender<Event>,
) {
    // An event with only an ID dispatches nothing, but clients record it as
    // the last event ID: one that reconnects before any commit resumes here.
    if sender
        .send(Event::default().id(after.to_string()))
        .await
        .is_err()
    {
        return;
    }
    loop {
        // Seen before reading, so a commit announced during the read wakes
        // the wait below instead of being missed.
        commits.borrow_and_update();
        loop {
            let batch = match store.read_commits(after, &query, BATCH_SIZE).await {
                Ok(batch) => batch,
                Err(error) => {
                    tracing::warn!(%error, "ending a change log stream: the log cannot be read");
                    return;
                }
            };
            for commit in batch.commits {
                let event = Event::default()
                    .id(commit.position.to_string())
                    .event(CHANGE_LOG_COMMITTED_EVENT)
                    .json_data(&commit);
                let Ok(event) = event else {
                    tracing::error!(position = %commit.position, "a commit cannot be serialized");
                    return;
                };
                if sender.send(event).await.is_err() {
                    return;
                }
            }
            match batch.scanned_to {
                Some(position) => after = position,
                None => break,
            }
        }
        tokio::select! {
            changed = commits.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(REREAD_INTERVAL) => {}
        }
    }
}

/// Resolves when the process starts shutting down, and never if nothing can
/// signal it any more.
async fn shutting_down(mut shutdown: watch::Receiver<bool>) {
    if shutdown.wait_for(|stop| *stop).await.is_err() {
        pending::<()>().await;
    }
}
