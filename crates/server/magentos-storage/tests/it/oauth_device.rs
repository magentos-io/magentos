//! Integration tests for device authorizations: the encrypted device code,
//! the polling reservation, and the single claim that creates the connection.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use magentos_contracts::{
    ConnectionAuthMethod, ConnectionOwner, ConnectionProvider, CreateConnectionRequest,
    CreateOrganizationRequest, StartDeviceAuthorizationRequest,
};
use magentos_storage::{DevicePoll, SecretCipher, StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

const DEVICE_CODE: &str = "dc-secret-device-code";

fn store(pool: PgPool) -> Store {
    let cipher = SecretCipher::from_base64(&STANDARD.encode([9_u8; 32]), "v1".to_owned())
        .expect("test key must be valid");
    Store::with_secret_cipher(pool, cipher)
}

async fn started(store: &Store) -> (Uuid, ConnectionOwner) {
    let organization = store
        .create_organization(
            CreateOrganizationRequest {
                name: "acme".to_owned(),
            },
            "organization",
        )
        .await
        .unwrap()
        .id;
    let owner = ConnectionOwner::Organization(organization);
    let id = store
        .start_device_authorization(
            StartDeviceAuthorizationRequest {
                owner: owner.clone(),
                provider: ConnectionProvider::new("github").unwrap(),
                name: "terminal".to_owned(),
                provider_config: serde_json::json!({}),
            },
            DEVICE_CODE,
            5,
            900,
        )
        .await
        .unwrap();
    (id, owner)
}

fn connection(owner: &ConnectionOwner) -> CreateConnectionRequest {
    CreateConnectionRequest {
        owner: owner.clone(),
        provider: ConnectionProvider::new("github").unwrap(),
        auth_method: ConnectionAuthMethod::OAuth,
        name: "terminal".to_owned(),
        provider_config: serde_json::json!({}),
        credential: Some("gho_token".to_owned()),
    }
}

async fn let_the_interval_pass(pool: &PgPool) {
    sqlx::query(
        "UPDATE oauth_device_authorizations SET next_poll_at = now() - interval '1 second'",
    )
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_device_code_is_stored_encrypted_and_read_back(pool: PgPool) {
    let store = store(pool.clone());
    let (id, _) = started(&store).await;

    let ciphertext: Vec<u8> = sqlx::query_scalar(
        "SELECT secret.ciphertext FROM oauth_device_authorizations device
         JOIN encrypted_secrets secret ON secret.id = device.device_code_secret_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        !String::from_utf8_lossy(&ciphertext).contains(DEVICE_CODE),
        "the device code must not be stored in the clear"
    );

    let_the_interval_pass(&pool).await;
    let DevicePoll::Ready(pending) = store.begin_device_poll(id).await.unwrap() else {
        panic!("the interval has passed");
    };
    assert_eq!(pending.device_code, DEVICE_CODE);
    assert_eq!(pending.interval, 5);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_poll_inside_the_interval_is_not_let_through(pool: PgPool) {
    let store = store(pool.clone());
    let (id, _) = started(&store).await;

    // A fresh authorization already waits one interval: the provider has just
    // issued the code and the operator has not had time to act.
    assert!(matches!(
        store.begin_device_poll(id).await.unwrap(),
        DevicePoll::TooSoon { interval: 5 }
    ));

    let_the_interval_pass(&pool).await;
    assert!(matches!(
        store.begin_device_poll(id).await.unwrap(),
        DevicePoll::Ready(_)
    ));
    // That poll reserved the next interval.
    assert!(matches!(
        store.begin_device_poll(id).await.unwrap(),
        DevicePoll::TooSoon { .. }
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn slowing_down_lengthens_the_interval_and_never_shortens_it(pool: PgPool) {
    let store = store(pool.clone());
    let (id, _) = started(&store).await;

    store.slow_down_device_authorization(id, 10).await.unwrap();
    store.slow_down_device_authorization(id, 7).await.unwrap();
    store.slow_down_device_authorization(id, 500).await.unwrap();

    let interval: i32 =
        sqlx::query_scalar("SELECT interval_seconds FROM oauth_device_authorizations")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        interval, 60,
        "a provider cannot push the interval past a minute"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn two_polls_that_both_got_a_token_make_one_connection(pool: PgPool) {
    let store = store(pool.clone());
    let (id, owner) = started(&store).await;

    let (first, second) = tokio::join!(
        store.complete_device_authorization(id, connection(&owner)),
        store.complete_device_authorization(id, connection(&owner)),
    );

    let outcomes = [first, second];
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert!(
        outcomes
            .iter()
            .any(|outcome| matches!(outcome, Err(StorageError::OAuthAuthorizationInvalid)))
    );
    let connections: i64 = sqlx::query_scalar("SELECT count(*) FROM connections")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(connections, 1);
    // The device code is gone with the authorization.
    let secrets: i64 = sqlx::query_scalar("SELECT count(*) FROM encrypted_secrets")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(secrets, 1, "only the connection's own credential remains");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_abandoned_authorization_leaves_nothing_behind(pool: PgPool) {
    let store = store(pool.clone());
    let (id, _) = started(&store).await;

    store.abandon_device_authorization(id).await.unwrap();

    for table in ["oauth_device_authorizations", "encrypted_secrets"] {
        let rows: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 0, "{table}");
    }
    assert!(matches!(
        store.begin_device_poll(id).await,
        Err(StorageError::OAuthAuthorizationInvalid)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn polling_does_not_grow_the_change_log(pool: PgPool) {
    let store = store(pool.clone());
    let (id, _) = started(&store).await;
    let before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE table_name = 'oauth_device_authorizations'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    for _ in 0..3 {
        let_the_interval_pass(&pool).await;
        store.begin_device_poll(id).await.unwrap();
    }

    let after: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE table_name = 'oauth_device_authorizations'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        after, before,
        "the poll bookkeeping is not an auditable event"
    );
}
