//! Live delivery of attempt reports to server-sent event streams.
//!
//! One listener per process learns from PostgreSQL which task was reported on
//! and wakes the streams, which then read the database themselves: a missed
//! announcement delays a line but never loses it, and any replica serves any
//! stream (docs/adr/0007).

use std::{convert::Infallible, future::pending, time::Duration};

use axum::response::sse::Event;
use magentos_contracts::{
    AGENT_SIGNALS_EVENT, ATTEMPT_ACTIVITY_EVENT, ATTEMPT_OUTPUT_EVENT, AgentPrincipal,
    AttemptActivityList, ChangeLogPosition, LIVE_ATTEMPT_SECONDS, MAX_OUTPUT_PAGE, TaskId,
    capability,
};
use magentos_domain::authorization::{AgentReach, Grants};
use magentos_storage::{StorageError, Store};
use tokio::{
    sync::{broadcast, mpsc, watch},
    time::{Instant, sleep, sleep_until},
};
use tokio_stream::{Stream, StreamExt, wrappers::ReceiverStream};
use uuid::Uuid;

const BUFFERED_EVENTS: usize = 16;
const ANNOUNCEMENTS: usize = 256;
/// How often a quiet stream reads anyway, in case an announcement was lost.
const REREAD_INTERVAL: Duration = Duration::from_secs(15);
/// Least time between two snapshots of the activity.
const SNAPSHOT_PAUSE: Duration = Duration::from_secs(1);
/// How long a stream lasts. The client then reconnects and is authorized
/// again, so access that was taken away does not last.
const LIFETIME: Duration = Duration::from_secs(300);
const RECONNECT_PAUSE: Duration = Duration::from_secs(5);

/// Announces attempt reports to the streams of this process.
#[derive(Clone)]
pub(crate) struct AttemptFeed {
    store: Store,
    reports: broadcast::Sender<Uuid>,
    shutdown: watch::Receiver<bool>,
}

impl AttemptFeed {
    /// Starts the process's listener; streams end when `shutdown` turns true.
    pub(crate) fn start(store: Store, shutdown: watch::Receiver<bool>) -> Self {
        let (reports, _) = broadcast::channel(ANNOUNCEMENTS);
        tokio::spawn(listen(store.clone(), reports.clone()));
        Self {
            store,
            reports,
            shutdown,
        }
    }

    /// Streams the output of `task` after line `after` of attempt `epoch`.
    /// Without `pinned`, it moves on to later attempts as they appear, each
    /// only if `grants` still allow watching it.
    pub(crate) fn output(
        &self,
        task: TaskId,
        epoch: i64,
        after: i64,
        pinned: bool,
        grants: Grants,
    ) -> impl Stream<Item = Result<Event, Infallible>> + use<> {
        let (sender, receiver) = mpsc::channel(BUFFERED_EVENTS);
        let store = self.store.clone();
        let reports = self.reports.subscribe();
        self.run(sender.clone(), async move {
            relay_output(store, reports, sender, task, epoch, after, pinned, grants).await;
        });
        ReceiverStream::new(receiver).map(Ok)
    }

    /// Streams what the live attempts `reach` covers are doing: the whole
    /// list, then the whole list again whenever it changes.
    pub(crate) fn activity(
        &self,
        reach: AgentReach,
    ) -> impl Stream<Item = Result<Event, Infallible>> + use<> {
        let (sender, receiver) = mpsc::channel(BUFFERED_EVENTS);
        let store = self.store.clone();
        let reports = self.reports.subscribe();
        self.run(sender.clone(), async move {
            relay_activity(store, reports, sender, reach).await;
        });
        ReceiverStream::new(receiver).map(Ok)
    }

    /// Streams what concerns `agent`: now, then whenever a commit changes it.
    pub(crate) fn signals(
        &self,
        agent: AgentPrincipal,
        commits: watch::Receiver<ChangeLogPosition>,
    ) -> impl Stream<Item = Result<Event, Infallible>> + use<> {
        let (sender, receiver) = mpsc::channel(BUFFERED_EVENTS);
        let store = self.store.clone();
        self.run(sender.clone(), async move {
            relay_signals(store, commits, sender, agent).await;
        });
        ReceiverStream::new(receiver).map(Ok)
    }

    fn run(&self, client: mpsc::Sender<Event>, relay: impl Future<Output = ()> + Send + 'static) {
        let mut shutdown = self.shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = relay => {}
                () = client.closed() => {}
                () = sleep(LIFETIME) => {}
                () = async {
                    if shutdown.wait_for(|stop| *stop).await.is_err() {
                        pending::<()>().await;
                    }
                } => {}
            }
        });
    }
}

async fn listen(store: Store, reports: broadcast::Sender<Uuid>) {
    while !store.is_closed() {
        let result: Result<(), StorageError> = async {
            let mut listener = store.listen_for_attempts().await?;
            loop {
                // `None` means the connection dropped: streams re-read on
                // their own clock.
                if let Some(task) = listener.next().await? {
                    // Nobody listening is not a failure.
                    let _ = reports.send(task.0);
                }
            }
        }
        .await;
        if store.is_closed() {
            return;
        }
        if let Err(error) = result {
            tracing::warn!(%error, "the attempt listener failed; reconnecting");
        }
        sleep(RECONNECT_PAUSE).await;
    }
}

/// Waits until a report may concern the stream, or it is time to look anyway.
async fn wake(reports: &mut broadcast::Receiver<Uuid>, task: Option<TaskId>) {
    let deadline = Instant::now() + REREAD_INTERVAL;
    loop {
        tokio::select! {
            received = reports.recv() => match received {
                Ok(id) if task.is_some_and(|task| task.0 != id) => {}
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return,
                Err(broadcast::error::RecvError::Closed) => {
                    sleep_until(deadline).await;
                    return;
                }
            },
            () = sleep_until(deadline) => return,
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one stream's whole position and authority"
)]
async fn relay_output(
    store: Store,
    mut reports: broadcast::Receiver<Uuid>,
    sender: mpsc::Sender<Event>,
    task: TaskId,
    mut epoch: i64,
    mut after: i64,
    pinned: bool,
    grants: Grants,
) {
    loop {
        // Read before draining, so the old attempt is drained in full.
        let latest = if pinned {
            None
        } else {
            match store.latest_attempt_epoch(task).await {
                Ok(latest) => latest,
                Err(error) => return unreadable(error),
            }
        };
        loop {
            let page = match store
                .list_attempt_output(task, epoch, after, MAX_OUTPUT_PAGE)
                .await
            {
                Ok(page) => page,
                Err(error) => return unreadable(error),
            };
            if page.lines.is_empty() {
                break;
            }
            after = page.next;
            let event = Event::default()
                .id(format!("{epoch}:{after}"))
                .event(ATTEMPT_OUTPUT_EVENT)
                .json_data(&page);
            let Ok(event) = event else { return };
            if sender.send(event).await.is_err() {
                return;
            }
        }
        match latest {
            Some(latest) if latest > epoch => {
                // A later attempt may be another agent's, private to its owner.
                let location = match store.attempt_location(task, Some(latest)).await {
                    Ok(location) => location,
                    Err(error) => return unreadable(error),
                };
                let allowed = location.map_or_else(
                    || grants.allows_everywhere(capability::ATTEMPT_WATCH),
                    |location| {
                        grants
                            .allowing(capability::ATTEMPT_WATCH, location)
                            .is_some()
                    },
                );
                if !allowed {
                    return;
                }
                (epoch, after) = (latest, 0);
            }
            _ => wake(&mut reports, Some(task)).await,
        }
    }
}

async fn relay_activity(
    store: Store,
    mut reports: broadcast::Receiver<Uuid>,
    sender: mpsc::Sender<Event>,
    reach: AgentReach,
) {
    let window = Duration::from_secs(LIVE_ATTEMPT_SECONDS);
    let mut previous = None;
    loop {
        let attempts = match store.list_live_attempts(&reach, window).await {
            Ok(attempts) => attempts,
            Err(error) => return unreadable(error),
        };
        if previous.as_ref() != Some(&attempts) {
            let event =
                Event::default()
                    .event(ATTEMPT_ACTIVITY_EVENT)
                    .json_data(AttemptActivityList {
                        attempts: attempts.clone(),
                    });
            let Ok(event) = event else { return };
            if sender.send(event).await.is_err() {
                return;
            }
            previous = Some(attempts);
        }
        sleep(SNAPSHOT_PAUSE).await;
        wake(&mut reports, None).await;
    }
}

async fn relay_signals(
    store: Store,
    mut commits: watch::Receiver<ChangeLogPosition>,
    sender: mpsc::Sender<Event>,
    agent: AgentPrincipal,
) {
    let mut previous = None;
    loop {
        // Seen before reading, so a commit made meanwhile wakes the wait.
        commits.borrow_and_update();
        let signals = match store.agent_signals(agent).await {
            Ok(signals) => signals,
            Err(error) => return unreadable(error),
        };
        if previous.as_ref() != Some(&signals) {
            let Ok(event) = Event::default()
                .event(AGENT_SIGNALS_EVENT)
                .json_data(&signals)
            else {
                return;
            };
            if sender.send(event).await.is_err() {
                return;
            }
            previous = Some(signals);
        }
        sleep(SNAPSHOT_PAUSE).await;
        // Leases and reservations also lapse with time alone.
        tokio::select! {
            changed = commits.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = sleep(REREAD_INTERVAL) => {}
        }
    }
}

fn unreadable(error: StorageError) {
    tracing::warn!(%error, "ending an attempt stream: it cannot be read");
}
