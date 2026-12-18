//! What an attempt is doing and printing, sent to Magentos so people can
//! watch it (docs/RUNNER.md, "Watching attempts").
//!
//! Like telemetry, it never slows or fails a task. Lines wait in a bounded
//! queue that drops the oldest, a background task sends them in batches, and
//! a deployment without the route is left alone. Every line is redacted before
//! it is queued: it leaves the host.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use chrono::Utc;
use magentos_client::ApiClient;
use magentos_contracts::{
    ActivityReport, LivePhase, MAX_OUTPUT_LINE_BYTES, MAX_REPORT_LINES, MAX_REPORT_OUTPUT_BYTES,
    OutputLine, OutputSource, ReportAttemptRequest, TaskId,
};
use tokio::{sync::Notify, task::JoinHandle, time::Instant};
use uuid::Uuid;

use crate::{events::SessionEvent, secrets::Redactor, usage::Tally};

/// Most lines waiting to be sent.
const CAPACITY: usize = 2000;
/// How long a line waits for others to share its request.
const LINGER: Duration = Duration::from_millis(500);
/// How often the activity is sent when nothing happens.
const HEARTBEAT: Duration = Duration::from_secs(10);
/// How long the session waits for the last lines to leave.
const DRAIN: Duration = Duration::from_secs(5);

/// One attempt's live feed.
#[derive(Clone)]
pub struct Live {
    inner: Arc<Inner>,
}

struct Inner {
    state: Mutex<State>,
    wake: Notify,
    /// Whether output is sent, or the activity alone.
    output: bool,
}

struct State {
    queue: VecDeque<OutputLine>,
    last_seq: i64,
    /// Lines dropped since the last batch, and the number of the last one.
    dropped: (u64, i64),
    phase: LivePhase,
    round: u32,
    tally: Tally,
    redactor: Redactor,
    /// Messages passed to the model, not yet reported.
    delivered: Vec<Uuid>,
    changed: bool,
    closed: bool,
}

/// The background task of a [`Live`].
pub struct Feed {
    live: Live,
    handle: JoinHandle<()>,
}

impl Feed {
    /// Marks the attempt finished and waits, a few seconds at most, for what
    /// is left to leave.
    pub async fn finish(self) {
        {
            let mut state = self.live.state();
            state.phase = LivePhase::Finished;
            state.changed = true;
            state.closed = true;
        }
        self.live.inner.wake.notify_one();
        let abort = self.handle.abort_handle();
        if tokio::time::timeout(DRAIN, self.handle).await.is_err() {
            abort.abort();
        }
    }
}

impl Live {
    /// A feed of the attempt on `task` at `epoch`, sent through `api`.
    /// `output = false` sends the activity only.
    pub fn spawn(
        api: ApiClient,
        task: TaskId,
        epoch: i64,
        output: bool,
        redactor: Redactor,
    ) -> (Self, Feed) {
        let live = Self::new(output, redactor);
        let handle = tokio::spawn(deliver(api, task, epoch, live.clone()));
        let feed = Feed {
            live: live.clone(),
            handle,
        };
        (live, feed)
    }

    fn new(output: bool, redactor: Redactor) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    queue: VecDeque::new(),
                    last_seq: 0,
                    dropped: (0, 0),
                    phase: LivePhase::Preparing,
                    round: 0,
                    tally: Tally::default(),
                    redactor,
                    delivered: Vec::new(),
                    changed: true,
                    closed: false,
                }),
                wake: Notify::new(),
                output,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Replaces what is redacted, once the task's secrets are known.
    pub fn redact_with(&self, redactor: Redactor) {
        self.state().redactor = redactor;
    }

    /// The redactor of this attempt: every value it must keep out of output.
    pub fn redactor(&self) -> Redactor {
        self.state().redactor.clone()
    }

    /// Says in the next report that the model got message `id`.
    pub fn delivered(&self, id: Uuid) {
        let mut state = self.state();
        state.delivered.push(id);
        state.changed = true;
        drop(state);
        self.inner.wake.notify_one();
    }

    /// Queues a line of output.
    pub fn line(&self, source: OutputSource, text: &str) {
        let mut state = self.state();
        if source == OutputSource::Harness {
            state.changed |= state.tally.observe(text);
        }
        if !self.inner.output || state.closed {
            return;
        }
        let mut text = state.redactor.redact(text).replace('\0', "");
        if text.len() > MAX_OUTPUT_LINE_BYTES {
            let mut end = MAX_OUTPUT_LINE_BYTES - '…'.len_utf8();
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push('…');
        }
        state.last_seq += 1;
        let line = OutputLine {
            seq: state.last_seq,
            source,
            text,
            at: Utc::now(),
        };
        state.queue.push_back(line);
        if state.queue.len() > CAPACITY
            && let Some(oldest) = state.queue.pop_front()
        {
            state.dropped = (state.dropped.0 + 1, oldest.seq);
        }
        state.changed = true;
        drop(state);
        self.inner.wake.notify_one();
    }

    /// Follows the session: its events set the phase and are lines too.
    pub fn event(&self, event: &SessionEvent) {
        {
            let mut state = self.state();
            match event {
                SessionEvent::HarnessStarted { round } => {
                    state.phase = LivePhase::Harness;
                    state.round = *round;
                    state.tally.next_round();
                }
                SessionEvent::Asking { .. } => state.phase = LivePhase::Waiting,
                // The reply reached the model, which works again.
                SessionEvent::Message { .. } if state.phase == LivePhase::Waiting => {
                    state.phase = LivePhase::Harness;
                }
                SessionEvent::HarnessExited { .. } => state.phase = LivePhase::Checks,
                SessionEvent::ChecksPassed { .. } => state.phase = LivePhase::Publishing,
                _ => {}
            }
            state.changed = true;
        }
        self.line(OutputSource::Runner, &format!("{} {event}", event.kind()));
        self.inner.wake.notify_one();
    }

    /// The next batch, and what it says.
    fn batch(&self, epoch: i64) -> ReportAttemptRequest {
        let mut state = self.state();
        let mut lines = Vec::new();
        let (dropped, last_dropped) = std::mem::take(&mut state.dropped);
        if dropped > 0 {
            lines.push(OutputLine {
                seq: last_dropped,
                source: OutputSource::Runner,
                text: format!("{dropped} lines dropped: too many at once"),
                at: Utc::now(),
            });
        }
        let mut bytes = 0;
        while let Some(line) = state.queue.front() {
            bytes += line.text.len();
            if lines.len() == MAX_REPORT_LINES || bytes > MAX_REPORT_OUTPUT_BYTES {
                break;
            }
            lines.extend(state.queue.pop_front());
        }
        state.changed = false;
        let (input_tokens, output_tokens) = state.tally.totals();
        ReportAttemptRequest {
            lease_epoch: epoch,
            activity: ActivityReport {
                phase: state.phase,
                round: state.round,
                input_tokens,
                output_tokens,
            },
            lines,
            delivered: std::mem::take(&mut state.delivered),
        }
    }

    /// Puts back the lines of a batch that did not arrive.
    fn put_back(&self, lines: Vec<OutputLine>, delivered: Vec<Uuid>) {
        let mut state = self.state();
        state.delivered.extend(delivered);
        for line in lines.into_iter().rev() {
            if state.queue.len() == CAPACITY {
                state.dropped = (state.dropped.0 + 1, state.dropped.1.max(line.seq));
            } else {
                state.queue.push_front(line);
            }
        }
        state.changed = true;
    }
}

/// Sends the feed until it is closed and empty, or nobody wants it.
async fn deliver(api: ApiClient, task: TaskId, epoch: i64, live: Live) {
    let mut sent = Instant::now() - HEARTBEAT;
    let mut failures = 0;
    loop {
        let (changed, closed) = {
            let state = live.state();
            (state.changed || !state.queue.is_empty(), state.closed)
        };
        if !changed && closed {
            return;
        }
        if !changed && sent.elapsed() < HEARTBEAT {
            let _ = tokio::time::timeout_at(sent + HEARTBEAT, live.inner.wake.notified()).await;
            continue;
        }
        if !closed {
            tokio::time::sleep(LINGER).await;
        }
        let request = live.batch(epoch);
        sent = Instant::now();
        match api.report_attempt(task, &request).await {
            Ok(response) => {
                failures = 0;
                if response.truncated {
                    live.state().queue.clear();
                }
            }
            Err(error) if error.retryable => {
                failures += 1;
                live.put_back(request.lines, request.delivered);
                if closed && failures > 2 {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(failures.min(10))).await;
            }
            // An older API, or an attempt that is over: stop sending.
            Err(_) => {
                let mut state = live.state();
                state.closed = true;
                state.queue.clear();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::validate_report_attempt;

    use super::*;

    #[test]
    fn lines_are_redacted_cut_and_numbered() {
        let live = Live::new(true, Redactor::of_values([("TOKEN", "mag_secret_value")]));
        live.line(OutputSource::Harness, "token mag_secret_value\0");
        live.line(OutputSource::Check, &"é".repeat(MAX_OUTPUT_LINE_BYTES));
        live.event(&SessionEvent::HarnessStarted { round: 1 });

        let batch = live.batch(3);

        validate_report_attempt(&batch).unwrap();
        assert_eq!(batch.lines[0].text, "token [secret TOKEN]");
        assert!(batch.lines[1].text.ends_with('…'));
        assert_eq!(
            batch.lines.iter().map(|line| line.seq).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(batch.activity.phase, LivePhase::Harness);
        assert_eq!(batch.activity.round, 1);
    }

    #[test]
    fn a_full_queue_drops_the_oldest_and_says_so() {
        let live = Live::new(true, Redactor::default());
        for number in 0..CAPACITY + 3 {
            live.line(OutputSource::Harness, &number.to_string());
        }

        let batch = live.batch(1);

        validate_report_attempt(&batch).unwrap();
        assert_eq!(batch.lines[0].text, "3 lines dropped: too many at once");
        assert_eq!(batch.lines[1].text, "3");
    }

    #[test]
    fn without_output_only_the_activity_is_sent() {
        let live = Live::new(false, Redactor::default());
        live.line(OutputSource::Harness, "source code");

        assert!(live.batch(1).lines.is_empty());
    }
}
