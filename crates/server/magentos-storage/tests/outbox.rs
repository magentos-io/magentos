//! Integration tests for outbox delivery against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use std::{borrow::Cow, collections::HashSet, time::Duration};

use magentos_storage::{OutboxDelivery, OutboxDestination, StorageError, Store};
use serde_json::json;
use sqlx::{PgPool, migrate::Migrator};
use uuid::Uuid;

const HANDLED: &str = "io.magentos.test.handled.v1";
const OTHER: &str = "io.magentos.test.other.v1";
const VISIBILITY: Duration = Duration::from_secs(30);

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

async fn claim(store: &Store, limit: u32) -> Vec<OutboxDelivery> {
    store
        .claim_outbox(
            OutboxDestination::Integration,
            &[HANDLED],
            limit,
            VISIBILITY,
        )
        .await
        .unwrap()
}

/// Makes every claim lapse and every row due, as if the visibility timeout and
/// any retry delay had passed.
async fn lapse_claims(pool: &PgPool) {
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

async fn attempts(pool: &PgPool, id: Uuid) -> i32 {
    sqlx::query_scalar("SELECT attempts FROM outbox WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_claim_takes_only_due_rows_of_its_destination_and_event_types(pool: PgPool) {
    let store = Store::new(pool.clone());
    let wanted = queue(&pool, HANDLED, OutboxDestination::Integration).await;
    let other_type = queue(&pool, OTHER, OutboxDestination::Integration).await;
    let event_bus = queue(&pool, HANDLED, OutboxDestination::EventBus).await;
    let not_due = queue(&pool, HANDLED, OutboxDestination::Integration).await;
    sqlx::query("UPDATE outbox SET next_attempt_at = now() + interval '1 hour' WHERE id = $1")
        .bind(not_due)
        .execute(&pool)
        .await
        .unwrap();

    let claimed = claim(&store, 10).await;

    assert_eq!(
        claimed
            .iter()
            .map(|delivery| delivery.id.0)
            .collect::<Vec<_>>(),
        [wanted]
    );
    assert_eq!(claimed[0].attempt(), 1);
    assert_eq!(claimed[0].event.event_type, HANDLED);
    assert_eq!(claimed[0].event.aggregate_type, "test");
    for untouched in [other_type, event_bus, not_due] {
        assert_eq!(attempts(&pool, untouched).await, 0);
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_claim_of_every_event_takes_all_types_of_its_destination_only(pool: PgPool) {
    let store = Store::new(pool.clone());
    let handled = queue(&pool, HANDLED, OutboxDestination::EventBus).await;
    let other = queue(&pool, OTHER, OutboxDestination::EventBus).await;
    let integration = queue(&pool, HANDLED, OutboxDestination::Integration).await;

    let claimed = store
        .claim_every_outbox_event(OutboxDestination::EventBus, 10, VISIBILITY)
        .await
        .unwrap();
    let none = store
        .claim_every_outbox_event(OutboxDestination::EventBus, 0, VISIBILITY)
        .await
        .unwrap();

    assert_eq!(
        claimed
            .iter()
            .map(|delivery| delivery.id.0)
            .collect::<HashSet<_>>(),
        HashSet::from([handled, other])
    );
    assert!(none.is_empty());
    assert_eq!(attempts(&pool, integration).await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_claim_without_event_types_or_room_takes_nothing(pool: PgPool) {
    let store = Store::new(pool.clone());
    let id = queue(&pool, HANDLED, OutboxDestination::Integration).await;

    let none = store
        .claim_outbox(OutboxDestination::Integration, &[], 10, VISIBILITY)
        .await
        .unwrap();
    let zero = store
        .claim_outbox(OutboxDestination::Integration, &[HANDLED], 0, VISIBILITY)
        .await
        .unwrap();

    assert!(none.is_empty() && zero.is_empty());
    assert_eq!(attempts(&pool, id).await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn concurrent_claims_never_share_a_row(pool: PgPool) {
    let store = Store::new(pool.clone());
    let mut queued = HashSet::new();
    for _ in 0..40 {
        queued.insert(queue(&pool, HANDLED, OutboxDestination::Integration).await);
    }

    let claims = race_four_claims(&store).await;

    let mut seen = HashSet::new();
    for delivery in claims.iter().flatten() {
        assert!(seen.insert(delivery.id.0), "row claimed twice");
    }
    assert_eq!(seen, queued);
}

/// Four claims of up to 15 rows each, racing.
async fn race_four_claims(store: &Store) -> [Vec<OutboxDelivery>; 4] {
    let (a, b, c, d) = tokio::join!(
        claim(store, 15),
        claim(store, 15),
        claim(store, 15),
        claim(store, 15)
    );
    [a, b, c, d]
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_lapsed_claim_is_redelivered_and_fenced_off(pool: PgPool) {
    let store = Store::new(pool.clone());
    queue(&pool, HANDLED, OutboxDestination::Integration).await;
    let first = claim(&store, 1).await.remove(0);

    assert!(
        claim(&store, 1).await.is_empty(),
        "a live claim must hide the row"
    );

    lapse_claims(&pool).await;
    let second = claim(&store, 1).await.remove(0);

    assert_eq!(second.id, first.id);
    assert_eq!(second.attempt(), 2);
    assert!(matches!(
        store.complete_outbox(&first).await,
        Err(StorageError::DeliveryClaimLost)
    ));
    store.complete_outbox(&second).await.unwrap();
    let published: bool =
        sqlx::query_scalar("SELECT published_at IS NOT NULL FROM outbox WHERE id = $1")
            .bind(second.id.0)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(published);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_lapsed_claim_cannot_settle_even_before_anyone_reclaims(pool: PgPool) {
    let store = Store::new(pool.clone());
    queue(&pool, HANDLED, OutboxDestination::Integration).await;
    let delivery = claim(&store, 1).await.remove(0);

    lapse_claims(&pool).await;

    for settled in [
        store.complete_outbox(&delivery).await,
        store
            .retry_outbox(&delivery, Duration::from_secs(5), "late")
            .await,
        store.dead_letter_outbox(&delivery, "late").await,
    ] {
        assert!(matches!(settled, Err(StorageError::DeliveryClaimLost)));
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_retry_records_the_error_and_the_next_attempt(pool: PgPool) {
    let store = Store::new(pool.clone());
    let id = queue(&pool, HANDLED, OutboxDestination::Integration).await;
    let delivery = claim(&store, 1).await.remove(0);

    store
        .retry_outbox(&delivery, Duration::from_secs(90), "host unreachable")
        .await
        .unwrap();

    let (last_error, delay): (Option<String>, f64) = sqlx::query_as(
        "SELECT last_error, EXTRACT(EPOCH FROM next_attempt_at - now())::float8
         FROM outbox WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(last_error.as_deref(), Some("host unreachable"));
    assert!((85.0..=90.0).contains(&delay), "{delay}");
    assert!(
        claim(&store, 1).await.is_empty(),
        "a retried row waits for its delay"
    );
    assert!(
        matches!(
            store.complete_outbox(&delivery).await,
            Err(StorageError::DeliveryClaimLost)
        ),
        "a released row is no longer the claimant's to settle"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn settled_rows_are_never_claimed_again(pool: PgPool) {
    let store = Store::new(pool.clone());
    queue(&pool, HANDLED, OutboxDestination::Integration).await;
    queue(&pool, HANDLED, OutboxDestination::Integration).await;
    let [published, dead] = <[OutboxDelivery; 2]>::try_from(claim(&store, 2).await).unwrap();

    store.complete_outbox(&published).await.unwrap();
    store.dead_letter_outbox(&dead, "poison").await.unwrap();
    lapse_claims(&pool).await;

    assert!(claim(&store, 10).await.is_empty());
    let dead_letter: (bool, Option<String>) =
        sqlx::query_as("SELECT dead_lettered_at IS NOT NULL, last_error FROM outbox WHERE id = $1")
            .bind(dead.id.0)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(dead_letter, (true, Some("poison".to_owned())));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn identifiers_outside_the_io_magentos_namespace_are_refused(pool: PgPool) {
    let bare_event = sqlx::query(
        "INSERT INTO events (aggregate_type, aggregate_id, sequence, event_type, payload)
         VALUES ('test', $1, 1, 'magentos.test.handled.v1', '{}')",
    )
    .bind(Uuid::new_v4())
    .execute(&pool)
    .await;
    assert!(bare_event.is_err());

    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events (aggregate_type, aggregate_id, sequence, event_type, payload)
         VALUES ('test', $1, 1, $2, '{}') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(HANDLED)
    .fetch_one(&pool)
    .await
    .unwrap();
    for destination in [Some("event_bus"), None] {
        let row = sqlx::query(match destination {
            Some(_) => "INSERT INTO outbox (id, event_id, destination) VALUES ($1, $2, $3)",
            None => "INSERT INTO outbox (id, event_id) VALUES ($1, $2)",
        })
        .bind(Uuid::new_v4())
        .bind(event_id);
        let row = match destination {
            Some(destination) => row.bind(destination),
            None => row,
        };
        assert!(row.execute(&pool).await.is_err(), "{destination:?}");
    }
}

/// Rows written before the `io.magentos` namespace are renamed by migration
/// 0015, and nothing else is.
#[sqlx::test(migrations = false)]
async fn the_namespace_migration_renames_legacy_identifiers(pool: PgPool) {
    const NAMESPACE_MIGRATION: i64 = 15;
    let migrator = &magentos_storage::MIGRATOR;
    let legacy = Migrator {
        migrations: Cow::Owned(
            migrator
                .migrations
                .iter()
                .filter(|migration| migration.version < NAMESPACE_MIGRATION)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    legacy.run(&pool).await.unwrap();

    let organization = Uuid::new_v4();
    let legacy_mrn = format!("mrn:magentos:organization:{organization}");
    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events (aggregate_type, aggregate_id, sequence, event_type, payload)
         VALUES ('organization', $1, 1, 'magentos.organization.created.v1', $2) RETURNING id",
    )
    .bind(organization)
    .bind(json!({"mrn": legacy_mrn, "name": "see mrn:magentos: mid-text"}))
    .fetch_one(&pool)
    .await
    .unwrap();
    // Before 0015 the destination defaulted to the bare `event_bus`.
    sqlx::query("INSERT INTO outbox (id, event_id) VALUES ($1, $2)")
        .bind(Uuid::new_v4())
        .bind(event_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO idempotency_keys
            (scope, key, request_hash, response_status, response_body, expires_at)
         VALUES ('organizations.create', 'operator:key-1', 'hash', 201, $1, now() + interval '1 day')",
    )
    .bind(json!({"id": organization, "mrn": legacy_mrn}))
    .execute(&pool)
    .await
    .unwrap();

    migrator.run(&pool).await.unwrap();

    let new_mrn = format!("mrn:io.magentos:organization:{organization}");
    let (event_type, payload): (String, serde_json::Value) =
        sqlx::query_as("SELECT event_type, payload FROM events WHERE id = $1")
            .bind(event_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(event_type, "io.magentos.organization.created.v1");
    assert_eq!(
        payload,
        json!({"mrn": new_mrn, "name": "see mrn:magentos: mid-text"})
    );
    let destination: String = sqlx::query_scalar("SELECT destination FROM outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(destination, "io.magentos.event_bus");
    let response: serde_json::Value =
        sqlx::query_scalar("SELECT response_body FROM idempotency_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(response, json!({"id": organization, "mrn": new_mrn}));
}
