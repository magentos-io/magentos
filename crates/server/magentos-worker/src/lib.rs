//! Background worker that drains the PostgreSQL outbox.
//!
//! Every mutation queues its events in the `outbox` table, in the same
//! transaction. The worker claims the rows of its destination in short
//! transactions of their own (see `magentos_storage`'s outbox module), runs the
//! [`Handler`] registered for each event type outside any transaction, and then
//! records the outcome: delivered, retried with backoff, or dead-lettered. It
//! claims only the event types it has handlers for, so the other rows wait,
//! untouched, for a worker that handles them.
//!
//! The worker runs as its own `magentos-worker` process, or inside the API
//! process when `MAGENTOS_EMBEDDED_WORKER` is set. Any number of workers may
//! run at once: claims skip each other's rows. Configuration comes from the
//! environment (see [`config`]).

pub mod accounts;
pub mod attempts;
pub mod bus;
pub mod config;
pub mod flows;
pub mod guardrails;
pub mod handler;
pub mod integration;
pub mod leases;
pub mod placement;

use std::{collections::HashMap, sync::Arc, time::Duration};

use magentos_contracts::Principal;
use magentos_domain::RetryDecision;
use magentos_providers::GitHostRegistry;
use magentos_storage::{
    ChangeContext, OutboxDelivery, OutboxDestination, StorageError, Store, with_change_context,
};
use tokio::{sync::watch, task::JoinSet};
use tracing::Instrument;
use tracing_subscriber::EnvFilter;

pub use bus::{EventBusSettings, event_bus_worker};
pub use config::{ConfigError, WorkerSettings};
pub use handler::{Handler, HandlerError};
pub use integration::integration_handlers;

/// Log filter used when `RUST_LOG` is unset.
pub const DEFAULT_LOG_FILTER: &str = "magentos_worker=info";
/// Longest pause after repeated database failures.
const MAX_ERROR_PAUSE: Duration = Duration::from_secs(30);
/// Share of the visibility timeout a handler may use; the rest is left to
/// record its outcome before the claim lapses.
const HANDLER_SHARE_OF_VISIBILITY: f64 = 0.9;

/// Sends logs to standard output.
pub fn init_logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| DEFAULT_LOG_FILTER.into()),
        )
        .init();
}

/// Resolves once the process is asked to stop: Ctrl+C, or SIGTERM on Unix,
/// which `docker stop` and Kubernetes send.
pub async fn shutdown_signal() {
    let interrupt = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install the Ctrl+C handler");
    };
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install the SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}

/// Returns a receiver that turns `true` once [`shutdown_signal`] resolves.
///
/// Must be called inside a Tokio runtime. Every clone observes the same signal,
/// so an HTTP server and a worker can stop together.
pub fn shutdown_on_signal() -> watch::Receiver<bool> {
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stop.send(true);
    });
    stopped
}

/// Everything a process needs to run its workers, read from the environment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkerConfig {
    /// How every worker claims, paces, and retries deliveries.
    pub settings: WorkerSettings,
    /// The event bus, when `MAGENTOS_NATS_URL` turns it on.
    pub bus: Option<EventBusSettings>,
    /// Where the planner reads estimates, when analytics is deployed.
    pub analytics: Option<config::AnalyticsSettings>,
}

impl WorkerConfig {
    /// Reads the worker and event bus settings from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Ok(Self {
            settings: WorkerSettings::from_env()?,
            bus: EventBusSettings::from_env()?,
            analytics: config::AnalyticsSettings::from_env()?,
        })
    }
}

/// Builds the workers a process runs: change integration, and the event bus
/// publisher when the bus is on.
///
/// Fails when the bus is on and NATS cannot be reached or refuses the stream.
pub async fn deployment_workers(
    store: Store,
    git_hosts: GitHostRegistry,
    config: &WorkerConfig,
) -> Result<Vec<Worker>, async_nats::Error> {
    let integration = integration_handlers(store.clone(), git_hosts)
        .into_iter()
        .fold(
            Worker::new(store.clone(), config.settings),
            Worker::with_handler,
        );
    let mut workers = vec![integration];
    if let Some(bus) = &config.bus {
        workers.push(event_bus_worker(store, config.settings, bus).await?);
    }
    Ok(workers)
}

/// Runs `workers` side by side until `shutdown` turns `true`, then waits for
/// each to let its handlers in flight finish. When the bus is on, the
/// control plane's copy of the identity service's accounts follows them too,
/// and lapsed leases are recorded every `lease_sweep_interval`. The placement
/// planner reserves tasks for runner slots every `placement_interval`. Attempt
/// output older than `attempt_retention` is deleted.
pub async fn run_deployment(
    store: Store,
    workers: Vec<Worker>,
    config: &WorkerConfig,
    shutdown: watch::Receiver<bool>,
) {
    let sweep = tokio::spawn(leases::sweep_lapsed_leases(
        store.clone(),
        config.settings.lease_sweep_interval,
        shutdown.clone(),
    ));
    let flow_sweep = tokio::spawn(flows::sweep_flows(
        store.clone(),
        config.settings.lease_sweep_interval,
        shutdown.clone(),
    ));
    let pruner = tokio::spawn(attempts::prune_attempts(
        store.clone(),
        config.settings.attempt_retention,
        shutdown.clone(),
    ));
    let planner = tokio::spawn(placement::run_planner(
        store.clone(),
        config
            .analytics
            .as_ref()
            .map(config::AnalyticsSettings::client),
        config.settings.placement_interval,
        shutdown.clone(),
    ));
    let accounts = config
        .bus
        .clone()
        .map(|bus| tokio::spawn(accounts::consume_accounts(store, bus, shutdown.clone())));
    run_workers(workers, shutdown).await;
    if let Err(error) = sweep.await {
        tracing::error!(%error, "the lease sweep stopped abnormally");
    }
    if let Err(error) = flow_sweep.await {
        tracing::error!(%error, "the flow sweep stopped abnormally");
    }
    if let Err(error) = pruner.await {
        tracing::error!(%error, "the attempt pruner stopped abnormally");
    }
    if let Err(error) = planner.await {
        tracing::error!(%error, "the placement planner stopped abnormally");
    }
    if let Some(accounts) = accounts
        && let Err(error) = accounts.await
    {
        tracing::error!(%error, "the account consumer stopped abnormally");
    }
}

/// Runs `workers` side by side until `shutdown` turns `true`, then waits for
/// each to let its handlers in flight finish.
pub async fn run_workers(workers: Vec<Worker>, shutdown: watch::Receiver<bool>) {
    let mut running = JoinSet::new();
    for worker in workers {
        let shutdown = shutdown.clone();
        running.spawn(async move { worker.run(shutdown).await });
    }
    while let Some(joined) = running.join_next().await {
        if let Err(error) = joined {
            tracing::error!(%error, "a worker stopped abnormally");
        }
    }
}

/// What a worker did with the rows it claimed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DrainReport {
    /// Deliveries completed.
    pub completed: usize,
    /// Deliveries released for a later attempt.
    pub retried: usize,
    /// Deliveries released for a later look, waiting on something outside.
    pub postponed: usize,
    /// Deliveries given up on.
    pub dead_lettered: usize,
    /// Deliveries whose outcome could not be recorded, because the claim was
    /// lost or the database failed. They are redelivered once the claim lapses.
    pub unsettled: usize,
}

impl DrainReport {
    fn record(&mut self, settlement: Settlement) {
        match settlement {
            Settlement::Completed => self.completed += 1,
            Settlement::Retried => self.retried += 1,
            Settlement::Postponed => self.postponed += 1,
            Settlement::DeadLettered => self.dead_lettered += 1,
            Settlement::Unsettled => self.unsettled += 1,
        }
    }
}

/// How one delivery ended.
#[derive(Clone, Copy, Debug)]
enum Settlement {
    Completed,
    Retried,
    Postponed,
    DeadLettered,
    Unsettled,
}

/// What the handler made of one delivery, before it is recorded.
enum Outcome {
    Done,
    Wait(Duration, String),
    Retry(String),
    GiveUp(String),
}

/// Drains one outbox destination with the handlers registered on it.
#[derive(Clone)]
pub struct Worker {
    store: Store,
    settings: WorkerSettings,
    destination: OutboxDestination,
    handlers: Arc<HashMap<&'static str, Arc<dyn Handler>>>,
    /// Handler of every event of the destination, whatever its type, in
    /// place of `handlers`.
    every_event: Option<Arc<dyn Handler>>,
}

impl Worker {
    /// Creates a worker for the integration destination.
    ///
    /// It has no handler yet: until one is registered, it claims nothing and
    /// every row waits for a worker that handles it.
    pub fn new(store: Store, settings: WorkerSettings) -> Self {
        Self {
            store,
            settings,
            destination: OutboxDestination::Integration,
            handlers: Arc::default(),
            every_event: None,
        }
    }

    /// Creates a worker that hands every event queued for `destination` to
    /// `handler`, whatever its type, such as the event bus publisher.
    pub fn for_every_event(
        store: Store,
        settings: WorkerSettings,
        destination: OutboxDestination,
        handler: Arc<dyn Handler>,
    ) -> Self {
        Self {
            store,
            settings,
            destination,
            handlers: Arc::default(),
            every_event: Some(handler),
        }
    }

    /// Registers `handler` for its event type, replacing an earlier one.
    pub fn with_handler(mut self, handler: Arc<dyn Handler>) -> Self {
        Arc::make_mut(&mut self.handlers).insert(handler.event_type(), handler);
        self
    }

    /// Event types this worker claims, in name order. A worker of every
    /// event names none.
    pub fn event_types(&self) -> Vec<&'static str> {
        let mut event_types: Vec<_> = self.handlers.keys().copied().collect();
        event_types.sort_unstable();
        event_types
    }

    /// Handles every due row once, then returns what it did.
    ///
    /// Rows released for a later attempt are not waited for. Fails only when a
    /// claim fails.
    pub async fn drain(&self) -> Result<DrainReport, StorageError> {
        with_change_context(worker_context(None), async {
            let mut report = DrainReport::default();
            while self.process_batch(&mut report).await? > 0 {}
            Ok(report)
        })
        .await
    }

    /// Handles rows as they become due until `shutdown` turns `true` or its
    /// sender is dropped.
    ///
    /// A full batch is followed at once by another claim; an empty one by a
    /// pause of `poll_interval`. Database failures are logged and retried with
    /// a growing pause, so the worker never stops on its own. On shutdown it
    /// claims nothing more, lets the handlers in flight finish, and returns.
    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) {
        tracing::info!(
            destination = self.destination.as_str(),
            event_types = ?self.event_types(),
            every_event = self.every_event.is_some(),
            "worker started"
        );
        if self.handlers.is_empty() && self.every_event.is_none() {
            tracing::info!("no handler is registered: rows wait for a worker that handles them");
        }

        with_change_context(worker_context(None), async {
            let mut failures = 0_u32;
            loop {
                if *shutdown.borrow() {
                    break;
                }
                let mut report = DrainReport::default();
                let pause = match self.process_batch(&mut report).await {
                    Ok(claimed) if claimed >= self.batch_size() => {
                        failures = 0;
                        continue;
                    }
                    Ok(_) => {
                        failures = 0;
                        self.settings.poll_interval
                    }
                    Err(error) => {
                        failures = failures.saturating_add(1);
                        let pause = error_pause(self.settings.poll_interval, failures);
                        tracing::error!(%error, ?pause, "claiming outbox rows failed");
                        pause
                    }
                };
                tokio::select! {
                    () = tokio::time::sleep(pause) => {}
                    _ = shutdown.wait_for(|stop| *stop) => break,
                }
            }
        })
        .await;

        tracing::info!("worker stopped");
    }

    fn batch_size(&self) -> usize {
        usize::try_from(self.settings.concurrency).unwrap_or(usize::MAX)
    }

    /// Claims one batch, handles it concurrently, and waits for every
    /// delivery to settle. Returns how many rows were claimed.
    async fn process_batch(&self, report: &mut DrainReport) -> Result<usize, StorageError> {
        let deliveries = if self.every_event.is_some() {
            self.store
                .claim_every_outbox_event(
                    self.destination,
                    self.settings.concurrency,
                    self.settings.visibility_timeout,
                )
                .await?
        } else {
            self.store
                .claim_outbox(
                    self.destination,
                    &self.event_types(),
                    self.settings.concurrency,
                    self.settings.visibility_timeout,
                )
                .await?
        };
        let claimed = deliveries.len();

        let mut in_flight = JoinSet::new();
        for delivery in deliveries {
            let worker = self.clone();
            let span = tracing::info_span!(
                "delivery",
                mrn = delivery.id.mrn().as_str(),
                attempt = delivery.attempt(),
                event_type = delivery.event.event_type.as_str(),
            );
            // The change context is task-local: a spawned task enters its own.
            in_flight.spawn(
                with_change_context(worker_context(Some(&delivery)), async move {
                    worker.deliver(delivery).await
                })
                .instrument(span),
            );
        }
        while let Some(joined) = in_flight.join_next().await {
            match joined {
                Ok(settlement) => report.record(settlement),
                Err(error) => {
                    tracing::error!(%error, "a delivery task failed; the row is redelivered");
                    report.record(Settlement::Unsettled);
                }
            }
        }
        Ok(claimed)
    }

    /// Runs the handler for one delivery and records the outcome.
    async fn deliver(&self, delivery: OutboxDelivery) -> Settlement {
        let attempt = delivery.attempt();
        let outcome = if attempt > self.settings.retry.max_attempts {
            // Every earlier claim lapsed without an outcome: the handler keeps
            // crashing or hanging the worker.
            Outcome::GiveUp(format!(
                "claimed {attempt} times without an outcome; the handler was not run again"
            ))
        } else {
            self.handle(&delivery).await
        };

        let recorded = match outcome {
            Outcome::Done => self
                .store
                .complete_outbox(&delivery)
                .await
                .map(|()| Settlement::Completed),
            Outcome::Wait(delay, reason) => {
                tracing::info!(%reason, ?delay, "delivery waits; looking again later");
                self.store
                    .postpone_outbox(&delivery, delay)
                    .await
                    .map(|()| Settlement::Postponed)
            }
            Outcome::Retry(error) => match self.settings.retry.after_failure(attempt) {
                RetryDecision::RetryAfter(delay) => {
                    tracing::warn!(%error, ?delay, "delivery failed; retrying later");
                    self.store
                        .retry_outbox(&delivery, delay, &error)
                        .await
                        .map(|()| Settlement::Retried)
                }
                RetryDecision::GiveUp => self.dead_letter(&delivery, &error).await,
            },
            Outcome::GiveUp(error) => self.dead_letter(&delivery, &error).await,
        };

        recorded.unwrap_or_else(|error| {
            match error {
                StorageError::DeliveryClaimLost => tracing::warn!(
                    "the claim lapsed before the outcome was recorded; the row is redelivered"
                ),
                error => tracing::error!(%error, "recording the outcome failed"),
            }
            Settlement::Unsettled
        })
    }

    async fn handle(&self, delivery: &OutboxDelivery) -> Outcome {
        let handler = self
            .every_event
            .as_ref()
            .or_else(|| self.handlers.get(delivery.event.event_type.as_str()));
        let Some(handler) = handler else {
            // Claims ask only for registered event types.
            return Outcome::Retry("no handler is registered for this event type".to_owned());
        };
        let deadline = self
            .settings
            .visibility_timeout
            .mul_f64(HANDLER_SHARE_OF_VISIBILITY);
        match tokio::time::timeout(deadline, handler.handle(delivery)).await {
            Ok(Ok(())) => Outcome::Done,
            Ok(Err(HandlerError::Retryable(error))) => Outcome::Retry(error),
            Ok(Err(HandlerError::Permanent(error))) => Outcome::GiveUp(error),
            Ok(Err(HandlerError::NotYet { after, reason })) => Outcome::Wait(after, reason),
            Err(_) => Outcome::Retry(format!("the handler did not finish within {deadline:?}")),
        }
    }

    async fn dead_letter(
        &self,
        delivery: &OutboxDelivery,
        error: &str,
    ) -> Result<Settlement, StorageError> {
        tracing::error!(%error, "delivery dead-lettered");
        self.store
            .dead_letter_outbox(delivery, error)
            .await
            .map(|()| Settlement::DeadLettered)
    }
}

/// Attributes storage writes to the worker. A delivery's writes carry its
/// resource name and attempt as their request id.
fn worker_context(delivery: Option<&OutboxDelivery>) -> ChangeContext {
    ChangeContext {
        principal: Some(Principal::Worker),
        request_id: delivery
            .map(|delivery| format!("{}:{}", delivery.id.mrn().as_str(), delivery.attempt())),
    }
}

/// Pause after `failures` consecutive database failures: it doubles from the
/// poll interval up to [`MAX_ERROR_PAUSE`].
fn error_pause(poll_interval: Duration, failures: u32) -> Duration {
    let factor = 1_u32
        .checked_shl(failures.saturating_sub(1))
        .unwrap_or(u32::MAX);
    poll_interval.saturating_mul(factor).min(MAX_ERROR_PAUSE)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{MAX_ERROR_PAUSE, error_pause};

    #[test]
    fn the_pause_after_database_failures_doubles_up_to_a_cap() {
        let poll = Duration::from_secs(1);

        assert_eq!(error_pause(poll, 1), Duration::from_secs(1));
        assert_eq!(error_pause(poll, 2), Duration::from_secs(2));
        assert_eq!(error_pause(poll, 3), Duration::from_secs(4));
        assert_eq!(error_pause(poll, 10), MAX_ERROR_PAUSE);
        assert_eq!(error_pause(poll, u32::MAX), MAX_ERROR_PAUSE);
    }
}
