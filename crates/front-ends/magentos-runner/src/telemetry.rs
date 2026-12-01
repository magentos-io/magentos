//! What a session tells analytics about its attempts: how long each phase and
//! check took, and the model tokens used (docs/ANALYTICS.md, "Reports from
//! runners").
//!
//! Reporting never slows or fails a task. Reports wait in a bounded queue
//! that drops what overflows, and a background task sends them in batches
//! under the agent's token. A deployment without analytics answers that it
//! has none, and the session stops reporting.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use chrono::{DateTime, Utc};
use magentos_client::ApiClient;
use magentos_contracts::{
    AttemptPhase, CheckReported, MAX_REPORTED_EVENTS, PhaseReported, Report, ReportEventsRequest,
    ReportOutcome, ReportedEvent, TaskId, UsageReported,
};
use tokio::{sync::mpsc, task::JoinHandle, time::Instant};
use uuid::Uuid;

use crate::usage::ModelUsage;

/// Most reports waiting to be sent; more are dropped.
pub const CAPACITY: usize = 512;
/// How long a report waits for others to share its request.
const LINGER: Duration = Duration::from_secs(2);
/// How many times a report is sent while analytics has not heard of its
/// attempt yet.
const RETRIES: u8 = 3;
/// How long the session waits for the last reports to leave when it stops.
const DRAIN: Duration = Duration::from_secs(5);

/// Sends a session's reports.
#[derive(Clone)]
pub struct Reporter {
    sender: Option<mpsc::Sender<ReportedEvent>>,
    dropped: Arc<AtomicU64>,
}

/// The background task sending reports; dropping every [`Reporter`] ends it.
pub struct Delivery(Option<JoinHandle<()>>);

impl Delivery {
    /// Waits, a few seconds at most, for the last reports to leave.
    pub async fn drain(self) {
        if let Some(handle) = self.0 {
            let _ = tokio::time::timeout(DRAIN, handle).await;
        }
    }
}

impl Reporter {
    /// A reporter sending through `api`, and the task that sends.
    pub fn spawn(api: ApiClient) -> (Self, Delivery) {
        let (sender, receiver) = mpsc::channel(CAPACITY);
        let handle = tokio::spawn(deliver(api, receiver));
        let reporter = Self {
            sender: Some(sender),
            dropped: Arc::default(),
        };
        (reporter, Delivery(Some(handle)))
    }

    /// A reporter that sends nothing: `runner.telemetry = false`.
    pub fn disabled() -> (Self, Delivery) {
        let reporter = Self {
            sender: None,
            dropped: Arc::default(),
        };
        (reporter, Delivery(None))
    }

    /// How many reports were dropped because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    fn send(&self, report: Report) {
        let Some(sender) = &self.sender else {
            return;
        };
        let event = ReportedEvent {
            id: Uuid::new_v4(),
            report,
        };
        if sender.try_send(event).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// A phase of the attempt `task` holds at `epoch`, from `started_at` to now.
    pub fn phase(
        &self,
        task: TaskId,
        epoch: i64,
        phase: AttemptPhase,
        started_at: DateTime<Utc>,
        succeeded: bool,
    ) {
        self.send(Report::Phase(PhaseReported {
            task_id: task,
            lease_epoch: epoch,
            phase,
            started_at,
            ended_at: Utc::now().max(started_at),
            succeeded,
        }));
    }

    /// A check run, from `started_at` to `ended_at`.
    pub fn check(
        &self,
        task: TaskId,
        epoch: i64,
        name: &str,
        started_at: DateTime<Utc>,
        ended_at: DateTime<Utc>,
        passed: bool,
    ) {
        self.send(Report::Check(CheckReported {
            task_id: task,
            lease_epoch: epoch,
            name: name.to_owned(),
            started_at,
            ended_at: ended_at.max(started_at),
            passed,
        }));
    }

    /// Tokens a model used for the attempt, as its harness reported them.
    pub fn usage(&self, task: TaskId, epoch: i64, usage: ModelUsage) {
        self.send(Report::Usage(UsageReported {
            task_id: task,
            lease_epoch: epoch,
            model: usage.model,
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            at: Utc::now(),
        }));
    }
}

/// Sends what `receiver` gets, in batches, until every sender is gone and
/// the queue is empty.
async fn deliver(api: ApiClient, mut receiver: mpsc::Receiver<ReportedEvent>) {
    // Reports analytics put off, with how many times each was sent.
    let mut waiting: Vec<(ReportedEvent, u8)> = Vec::new();
    let mut open = true;
    while open || !waiting.is_empty() {
        let mut batch = std::mem::take(&mut waiting);
        if open && batch.is_empty() {
            match receiver.recv().await {
                Some(event) => batch.push((event, 0)),
                None => open = false,
            }
        }
        // Lets reports gather, and gives put-off ones time to become known.
        let deadline = Instant::now() + LINGER;
        while open && batch.len() < MAX_REPORTED_EVENTS {
            match tokio::time::timeout_at(deadline, receiver.recv()).await {
                Ok(Some(event)) => batch.push((event, 0)),
                Ok(None) => open = false,
                Err(_) => break,
            }
        }
        if batch.is_empty() {
            continue;
        }
        let request = ReportEventsRequest {
            events: batch.iter().map(|(event, _)| event.clone()).collect(),
        };
        match api.analytics_report(&request).await {
            Ok(response) => {
                for ((event, sent), result) in batch.into_iter().zip(response.results) {
                    if result.outcome == ReportOutcome::Retry && sent + 1 < RETRIES {
                        waiting.push((event, sent + 1));
                    }
                }
            }
            // No analytics here: nothing will ever be recorded.
            Err(error) if error.code == "ANALYTICS_DISABLED" || error.http_status == Some(404) => {
                receiver.close();
                while receiver.recv().await.is_some() {}
                return;
            }
            // Away for now: keep them for the next request, once.
            Err(error) if error.retryable => {
                waiting = batch
                    .into_iter()
                    .filter(|(_, sent)| sent + 1 < RETRIES)
                    .map(|(event, sent)| (event, sent + 1))
                    .collect();
            }
            Err(_) => {}
        }
        if !open && !waiting.is_empty() {
            // Stopping: one more try for what is left, without lingering.
            waiting.retain(|(_, sent)| *sent + 1 < RETRIES);
        }
    }
}
