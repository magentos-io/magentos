//! The worker draining a real PostgreSQL outbox with test handlers.
//!
//! Requires `DATABASE_URL` (see `docs/LOCAL_DEVELOPMENT.md`); each test runs in
//! its own freshly migrated database. Handlers record what they do in a
//! `handled` table, so a test can count every run.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use magentos_contracts::CreateOrganizationRequest;
use magentos_domain::RetryPolicy;
use magentos_storage::{OutboxDelivery, OutboxDestination, StorageError, Store};
use magentos_worker::{DrainReport, Handler, HandlerError, Worker, WorkerSettings};
use sqlx::PgPool;
use tokio::sync::{Notify, watch};
use uuid::Uuid;

const EVENT_TYPE: &str = "io.magentos.test.happened.v1";
const MAX_ATTEMPTS: u32 = 3;

fn settings() -> WorkerSettings {
    WorkerSettings {
        concurrency: 4,
        poll_interval: Duration::from_millis(20),
        visibility_timeout: Duration::from_secs(30),
        retry: RetryPolicy {
            initial_delay: Duration::from_secs(60),
            max_delay: Duration::from_secs(600),
            max_attempts: MAX_ATTEMPTS,
        },
        lease_sweep_interval: Duration::from_secs(30),
        attempt_retention: Duration::from_secs(7 * 24 * 60 * 60),
        placement_interval: Duration::from_secs(15),
    }
}

async fn create_handled_table(pool: &PgPool) {
    sqlx::query("CREATE TABLE handled (event_id BIGINT NOT NULL, attempt INTEGER NOT NULL)")
        .execute(pool)
        .await
        .unwrap();
}

/// Queues one new event of `event_type` for `destination`, returning the row id.
async fn queue(pool: &PgPool, event_type: &str, destination: OutboxDestination) -> Uuid {
    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events (aggregate_type, aggregate_id, sequence, event_type, payload)
         VALUES ('test', $1, 1, $2, '{}') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(event_type)
    .fetch_one(pool)
    .await
    .unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO outbox (id, event_id, destination) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(event_id)
        .bind(destination.as_str())
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

/// Makes every row due again, as if its claim or retry delay had passed.
async fn make_due(pool: &PgPool) {
    sqlx::query(
        "UPDATE outbox
         SET next_attempt_at = now() - interval '1 second',
             claimed_until = CASE WHEN claimed_until IS NOT NULL
                                  THEN now() - interval '1 second' END",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// State of one outbox row.
#[derive(Debug, PartialEq)]
struct Row {
    attempts: i32,
    published: bool,
    dead_lettered: bool,
    last_error: Option<String>,
}

async fn row(pool: &PgPool, id: Uuid) -> Row {
    let (attempts, published, dead_lettered, last_error) = sqlx::query_as(
        "SELECT attempts, published_at IS NOT NULL, dead_lettered_at IS NOT NULL, last_error
         FROM outbox WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    Row {
        attempts,
        published,
        dead_lettered,
        last_error,
    }
}

/// How the recording handler ends each delivery.
#[derive(Clone, Copy)]
enum Behaviour {
    Succeed,
    FailRetryably,
    FailPermanently,
    Wait,
}

/// Records every delivery in `handled`, then ends it as `behaviour` says.
struct Recorder {
    pool: PgPool,
    behaviour: Behaviour,
}

#[async_trait]
impl Handler for Recorder {
    fn event_type(&self) -> &'static str {
        EVENT_TYPE
    }

    async fn handle(&self, delivery: &OutboxDelivery) -> Result<(), HandlerError> {
        sqlx::query("INSERT INTO handled (event_id, attempt) VALUES ($1, $2)")
            .bind(delivery.event.id)
            .bind(i32::try_from(delivery.attempt()).unwrap())
            .execute(&self.pool)
            .await
            .unwrap();
        match self.behaviour {
            Behaviour::Succeed => Ok(()),
            Behaviour::FailRetryably => Err(HandlerError::Retryable("host unreachable".into())),
            Behaviour::FailPermanently => Err(HandlerError::Permanent("payload unreadable".into())),
            Behaviour::Wait => Err(HandlerError::NotYet {
                after: Duration::from_secs(30),
                reason: "checks still running".into(),
            }),
        }
    }
}

fn worker(pool: &PgPool, behaviour: Behaviour) -> Worker {
    Worker::new(Store::new(pool.clone()), settings()).with_handler(Arc::new(Recorder {
        pool: pool.clone(),
        behaviour,
    }))
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn two_workers_handle_every_row_exactly_once(pool: PgPool) {
    create_handled_table(&pool).await;
    for _ in 0..50 {
        queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    }
    let first = worker(&pool, Behaviour::Succeed);
    let second = worker(&pool, Behaviour::Succeed);

    let (first, second) = tokio::join!(first.drain(), second.drain());

    assert_eq!(first.unwrap().completed + second.unwrap().completed, 50);
    assert_eq!(count(&pool, "SELECT count(*) FROM handled").await, 50);
    assert_eq!(
        count(&pool, "SELECT count(DISTINCT event_id) FROM handled").await,
        50
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM outbox WHERE published_at IS NOT NULL"
        )
        .await,
        50
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_retryable_failure_backs_off_then_dead_letters(pool: PgPool) {
    create_handled_table(&pool).await;
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let worker = worker(&pool, Behaviour::FailRetryably);

    let report = worker.drain().await.unwrap();

    assert_eq!(
        report,
        DrainReport {
            retried: 1,
            ..DrainReport::default()
        }
    );
    let delay: f64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM next_attempt_at - now())::float8 FROM outbox WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!((55.0..=60.0).contains(&delay), "first retry after {delay}s");

    make_due(&pool).await;
    worker.drain().await.unwrap();
    let delay: f64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM next_attempt_at - now())::float8 FROM outbox WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        (115.0..=120.0).contains(&delay),
        "second retry after {delay}s"
    );

    make_due(&pool).await;
    let report = worker.drain().await.unwrap();

    assert_eq!(report.dead_lettered, 1);
    assert_eq!(
        row(&pool, id).await,
        Row {
            attempts: 3,
            published: false,
            dead_lettered: true,
            last_error: Some("host unreachable".to_owned()),
        }
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM handled").await, 3);
    make_due(&pool).await;
    assert_eq!(worker.drain().await.unwrap(), DrainReport::default());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn waiting_looks_again_later_without_using_up_attempts(pool: PgPool) {
    create_handled_table(&pool).await;
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let worker = worker(&pool, Behaviour::Wait);

    for _ in 0..MAX_ATTEMPTS + 2 {
        let report = worker.drain().await.unwrap();
        assert_eq!(
            report,
            DrainReport {
                postponed: 1,
                ..DrainReport::default()
            }
        );
        make_due(&pool).await;
    }

    assert_eq!(
        row(&pool, id).await,
        Row {
            attempts: 0,
            published: false,
            dead_lettered: false,
            last_error: None,
        }
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM handled").await,
        i64::from(MAX_ATTEMPTS + 2)
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_permanent_failure_dead_letters_at_once(pool: PgPool) {
    create_handled_table(&pool).await;
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;

    let report = worker(&pool, Behaviour::FailPermanently)
        .drain()
        .await
        .unwrap();

    assert_eq!(report.dead_lettered, 1);
    assert_eq!(
        row(&pool, id).await,
        Row {
            attempts: 1,
            published: false,
            dead_lettered: true,
            last_error: Some("payload unreadable".to_owned()),
        }
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_row_whose_worker_died_is_redelivered_and_the_dead_worker_is_fenced_off(pool: PgPool) {
    create_handled_table(&pool).await;
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let store = Store::new(pool.clone());
    // The dead worker claimed the row, then never came back.
    let dead = store
        .claim_outbox(
            OutboxDestination::Integration,
            &[EVENT_TYPE],
            1,
            Duration::from_secs(30),
        )
        .await
        .unwrap()
        .remove(0);
    let worker = worker(&pool, Behaviour::Succeed);

    assert_eq!(
        worker.drain().await.unwrap(),
        DrainReport::default(),
        "a live claim hides the row"
    );
    make_due(&pool).await;
    let report = worker.drain().await.unwrap();

    assert_eq!(report.completed, 1);
    let attempts: Vec<i32> = sqlx::query_scalar("SELECT attempt FROM handled")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(attempts, [2]);
    assert!(row(&pool, id).await.published);
    assert!(matches!(
        store.complete_outbox(&dead).await,
        Err(StorageError::DeliveryClaimLost)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_row_that_keeps_losing_its_worker_is_dead_lettered_without_running(pool: PgPool) {
    create_handled_table(&pool).await;
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    // Every allowed attempt was claimed and none of them recorded an outcome.
    sqlx::query("UPDATE outbox SET attempts = $1 WHERE id = $2")
        .bind(i32::try_from(MAX_ATTEMPTS).unwrap())
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();

    let report = worker(&pool, Behaviour::Succeed).drain().await.unwrap();

    assert_eq!(report.dead_lettered, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM handled").await, 0);
    let row = row(&pool, id).await;
    assert!(row.dead_lettered);
    assert!(row.last_error.unwrap().contains("claimed 4 times"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn other_destinations_and_unhandled_event_types_are_left_alone(pool: PgPool) {
    create_handled_table(&pool).await;
    let event_bus = queue(&pool, EVENT_TYPE, OutboxDestination::EventBus).await;
    let unhandled = queue(
        &pool,
        "io.magentos.test.unhandled.v1",
        OutboxDestination::Integration,
    )
    .await;

    let report = worker(&pool, Behaviour::Succeed).drain().await.unwrap();

    assert_eq!(report, DrainReport::default());
    for untouched in [event_bus, unhandled] {
        assert_eq!(
            row(&pool, untouched).await,
            Row {
                attempts: 0,
                published: false,
                dead_lettered: false,
                last_error: None,
            }
        );
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_worker_of_every_event_handles_all_types_of_its_destination(pool: PgPool) {
    create_handled_table(&pool).await;
    let happened = queue(&pool, EVENT_TYPE, OutboxDestination::EventBus).await;
    let other = queue(
        &pool,
        "io.magentos.test.other.v1",
        OutboxDestination::EventBus,
    )
    .await;
    let integration = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let worker = Worker::for_every_event(
        Store::new(pool.clone()),
        settings(),
        OutboxDestination::EventBus,
        Arc::new(Recorder {
            pool: pool.clone(),
            behaviour: Behaviour::Succeed,
        }),
    );

    let report = worker.drain().await.unwrap();

    assert_eq!(report.completed, 2);
    for published in [happened, other] {
        assert!(row(&pool, published).await.published);
    }
    assert_eq!(row(&pool, integration).await.attempts, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_worker_without_handlers_claims_nothing(pool: PgPool) {
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let worker = Worker::new(Store::new(pool.clone()), settings());

    assert!(worker.event_types().is_empty());
    assert_eq!(worker.drain().await.unwrap(), DrainReport::default());
    assert_eq!(row(&pool, id).await.attempts, 0);
}

/// Creates an organization named after the delivery, through storage.
struct CreatesOrganization {
    store: Store,
}

#[async_trait]
impl Handler for CreatesOrganization {
    fn event_type(&self) -> &'static str {
        EVENT_TYPE
    }

    async fn handle(&self, delivery: &OutboxDelivery) -> Result<(), HandlerError> {
        self.store
            .create_organization(
                CreateOrganizationRequest {
                    name: format!("from-{}", delivery.id.0),
                },
                delivery.id.mrn().as_str(),
            )
            .await
            .map(|_| ())
            .map_err(|error| HandlerError::Retryable(error.to_string()))
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn handler_writes_are_attributed_to_the_worker(pool: PgPool) {
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let store = Store::new(pool.clone());
    let worker = Worker::new(store.clone(), settings())
        .with_handler(Arc::new(CreatesOrganization { store }));

    assert_eq!(worker.drain().await.unwrap().completed, 1);

    let (actor_kind, actor, request_id): (Option<String>, Option<Uuid>, Option<String>) =
        sqlx::query_as(
            "SELECT actor_kind, actor, request_id FROM change_log
             WHERE table_name = 'organizations'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(actor_kind.as_deref(), Some("worker"));
    assert_eq!(actor, None);
    assert_eq!(request_id, Some(format!("mrn:io.magentos:delivery:{id}:1")));
}

/// Signals when it starts, then waits to be released.
struct Blocking {
    started: Notify,
    release: Notify,
    finished: AtomicUsize,
}

#[async_trait]
impl Handler for Blocking {
    fn event_type(&self) -> &'static str {
        EVENT_TYPE
    }

    async fn handle(&self, _delivery: &OutboxDelivery) -> Result<(), HandlerError> {
        self.started.notify_one();
        self.release.notified().await;
        self.finished.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn shutdown_waits_for_the_handlers_in_flight(pool: PgPool) {
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let handler = Arc::new(Blocking {
        started: Notify::new(),
        release: Notify::new(),
        finished: AtomicUsize::new(0),
    });
    let worker = Worker::new(Store::new(pool.clone()), settings()).with_handler(handler.clone());
    let (stop, stopped) = watch::channel(false);
    let running = tokio::spawn(async move { worker.run(stopped).await });

    handler.started.notified().await;
    stop.send(true).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !running.is_finished(),
        "the worker stopped with a handler in flight"
    );

    handler.release.notify_one();
    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("the worker must stop once its handler finishes")
        .unwrap();
    assert_eq!(handler.finished.load(Ordering::SeqCst), 1);
    assert!(row(&pool, id).await.published);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_running_worker_picks_up_rows_queued_later(pool: PgPool) {
    create_handled_table(&pool).await;
    let worker = worker(&pool, Behaviour::Succeed);
    let (stop, stopped) = watch::channel(false);
    let running = tokio::spawn(async move { worker.run(stopped).await });

    tokio::time::sleep(Duration::from_millis(100)).await;
    let id = queue(&pool, EVENT_TYPE, OutboxDestination::Integration).await;
    let delivered = tokio::time::timeout(Duration::from_secs(10), async {
        while !row(&pool, id).await.published {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    stop.send(true).unwrap();
    running.await.unwrap();
    assert!(delivered.is_ok(), "the row was never delivered");
}
