//! What a session tells analytics about its attempts: how long each phase and
//! check took, and the model tokens used (docs/ANALYTICS.md, "Reports from
//! runners").
//!
//! Reporting never slows or fails a task. Reports wait in a bounded queue
//! that drops what overflows, and a background task sends them in batches
//! under the agent's token. A deployment without analytics answers that it
//! has none, and the session stops reporting.
//!
//! Phase starts, which show what an attempt is doing while it runs, travel
//! in requests of their own: an analytics service older than them refuses
//! the whole request, and the session then stops sending them alone.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use chrono::{DateTime, Utc};
use magentos_client::ApiClient;
use magentos_contracts::{
    AttemptPhase, CheckReported, MAX_REPORTED_EVENTS, PhaseReported, PhaseStarted, Report,
    ReportEventsRequest, ReportOutcome, ReportedEvent, TaskId, UsageReported,
};
use tokio::{sync::mpsc, task::JoinHandle, time::Instant};
use uuid::Uuid;

use crate::usage::{self, Meter, ModelUsage};

/// Most reports waiting to be sent; more are dropped.
pub const CAPACITY: usize = 512;
/// How long a report waits for others to share its request.
const LINGER: Duration = Duration::from_secs(2);
/// How many times a report is sent while analytics has not heard of its
/// attempt yet.
const RETRIES: u8 = 3;
/// How long the session waits for the last reports to leave when it stops.
const DRAIN: Duration = Duration::from_secs(5);
/// How often the tokens of a running harness round are reported.
pub const USAGE_INTERVAL: Duration = Duration::from_secs(30);

/// Reports a harness round's model tokens while it runs, every
/// [`USAGE_INTERVAL`], then the rest when it ends; dropping it stops the
/// readings.
pub struct Metering {
    reporter: Reporter,
    task: TaskId,
    epoch: i64,
    log: PathBuf,
    from: u64,
    meter: Arc<Mutex<Meter>>,
    readings: JoinHandle<()>,
}

impl Metering {
    /// Starts reading `log`, the harness's, from byte `from`, where this
    /// round begins.
    pub fn start(reporter: &Reporter, task: TaskId, epoch: i64, log: PathBuf, from: u64) -> Self {
        let meter = Arc::new(Mutex::new(Meter::default()));
        let readings = tokio::spawn({
            let (reporter, log, meter) = (reporter.clone(), log.clone(), meter.clone());
            async move {
                loop {
                    tokio::time::sleep(USAGE_INTERVAL).await;
                    let read = read_from(&log, from).await;
                    report(&reporter, task, epoch, &meter, usage::progress(&read));
                }
            }
        });
        Self {
            reporter: reporter.clone(),
            task,
            epoch,
            log,
            from,
            meter,
            readings,
        }
    }

    /// The round ended: reports what its `result` adds to what was reported
    /// along the way, or, without one, what its messages add.
    pub async fn finish(self) {
        self.readings.abort();
        let read = read_from(&self.log, self.from).await;
        let mut totals = usage::parse(&read);
        if totals.is_empty() {
            totals = usage::progress(&read);
        }
        report(&self.reporter, self.task, self.epoch, &self.meter, totals);
    }
}

impl Drop for Metering {
    fn drop(&mut self) {
        self.readings.abort();
    }
}

/// The log from byte `from` on; empty when it cannot be read.
async fn read_from(log: &std::path::Path, from: u64) -> String {
    let Ok(bytes) = tokio::fs::read(log).await else {
        return String::new();
    };
    let start = usize::try_from(from).unwrap_or(usize::MAX).min(bytes.len());
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// Reports what `totals` adds to what `meter` already reported.
fn report(
    reporter: &Reporter,
    task: TaskId,
    epoch: i64,
    meter: &Mutex<Meter>,
    totals: Vec<ModelUsage>,
) {
    let added = meter
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .delta(totals);
    for usage in added {
        reporter.usage(task, epoch, usage);
    }
}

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

    /// A phase of the attempt `task` holds at `epoch` starts at `started_at`.
    pub fn phase_started(
        &self,
        task: TaskId,
        epoch: i64,
        phase: AttemptPhase,
        started_at: DateTime<Utc>,
    ) {
        self.send(Report::PhaseStarted(PhaseStarted {
            task_id: task,
            lease_epoch: epoch,
            phase,
            started_at,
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
    // Until analytics refuses them: it may be older than phase starts.
    let mut starts_known = true;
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
        let (starts, others): (Vec<_>, Vec<_>) = batch
            .into_iter()
            .partition(|(event, _)| matches!(event.report, Report::PhaseStarted(_)));
        let mut sent = send(&api, others, &mut waiting).await;
        if starts_known && sent != Sent::Disabled {
            sent = send(&api, starts, &mut waiting).await;
            starts_known = sent != Sent::Refused;
        }
        if sent == Sent::Disabled {
            receiver.close();
            while receiver.recv().await.is_some() {}
            return;
        }
        if !open && !waiting.is_empty() {
            // Stopping: one more try for what is left, without lingering.
            waiting.retain(|(_, sent)| *sent + 1 < RETRIES);
        }
    }
}

/// What became of a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Sent {
    /// Answered, or put off until the next request.
    Done,
    /// No analytics here: nothing will ever be recorded.
    Disabled,
    /// Refused as a whole, and not worth sending again.
    Refused,
}

/// Sends `batch` in one request; what analytics puts off or cannot take now
/// joins `waiting`.
async fn send(
    api: &ApiClient,
    batch: Vec<(ReportedEvent, u8)>,
    waiting: &mut Vec<(ReportedEvent, u8)>,
) -> Sent {
    if batch.is_empty() {
        return Sent::Done;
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
            Sent::Done
        }
        Err(error) if error.code == "ANALYTICS_DISABLED" || error.http_status == Some(404) => {
            Sent::Disabled
        }
        // Away for now: keep them for the next request, once.
        Err(error) if error.retryable => {
            waiting.extend(
                batch
                    .into_iter()
                    .filter(|(_, sent)| sent + 1 < RETRIES)
                    .map(|(event, sent)| (event, sent + 1)),
            );
            Sent::Done
        }
        Err(_) => Sent::Refused,
    }
}
