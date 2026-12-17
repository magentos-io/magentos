//! The control plane's copy of the identity service's accounts: its users.
//!
//! Requires `DATABASE_URL`; see `docs/LOCAL_DEVELOPMENT.md`.

use crate::common;

use chrono::Utc;
use magentos_contracts::{AccountResponse, AccountStatus, EventEnvelope, IDENTITY_EVENT_SOURCE};
use magentos_storage::{StorageError, Store};
use serde_json::json;
use sqlx::PgPool;

/// An identity event at `position` about `account`.
fn event(position: i64, event_type: &str, account: &AccountResponse) -> EventEnvelope {
    let mut envelope = EventEnvelope::new(
        position,
        event_type,
        "account",
        account.id.0,
        position,
        Utc::now(),
        serde_json::to_value(account).unwrap(),
    );
    envelope.source = IDENTITY_EVENT_SOURCE.to_owned();
    envelope
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_account_becomes_a_user_and_follows_its_changes(pool: PgPool) {
    let store = Store::new(pool);
    let mut account = common::account("alice");

    assert!(
        store
            .apply_account_event(&event(1, "io.magentos.account.provisioned.v1", &account))
            .await
            .unwrap()
    );
    let user = store.get_user(account.id).await.unwrap();
    assert_eq!(
        (user.name.as_str(), user.email.as_deref()),
        ("alice", Some("alice@example.com"))
    );

    account.display_name = "Alice A.".to_owned();
    account.email = Some("alice.a@example.com".to_owned());
    assert!(
        store
            .apply_account_event(&event(2, "io.magentos.account.updated.v1", &account))
            .await
            .unwrap()
    );
    account.status = AccountStatus::Disabled;
    account.disabled_at = Some(Utc::now());
    assert!(
        store
            .apply_account_event(&event(3, "io.magentos.account.disabled.v1", &account))
            .await
            .unwrap()
    );

    let user = store.get_user(account.id).await.unwrap();
    assert_eq!(user.name, "Alice A.");
    assert_eq!(user.email.as_deref(), Some("alice.a@example.com"));
    assert!(user.disabled_at.is_some());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_redelivered_or_foreign_event_changes_nothing(pool: PgPool) {
    let store = Store::new(pool);
    let account = common::account("alice");
    let provisioned = event(1, "io.magentos.account.provisioned.v1", &account);
    assert!(store.apply_account_event(&provisioned).await.unwrap());

    // The same id again, even with other data, is a redelivery.
    let mut renamed = account.clone();
    renamed.display_name = "Mallory".to_owned();
    let replay = event(1, "io.magentos.account.updated.v1", &renamed);
    assert!(!store.apply_account_event(&replay).await.unwrap());
    assert_eq!(store.get_user(account.id).await.unwrap().name, "alice");

    // The control plane's own position 2 is not the identity service's.
    let mut own = event(2, "io.magentos.account.updated.v1", &renamed);
    own.source = magentos_contracts::EVENT_SOURCE.to_owned();
    let theirs = event(2, "io.magentos.account.updated.v1", &renamed);
    assert!(store.apply_account_event(&own).await.unwrap());
    assert!(store.apply_account_event(&theirs).await.unwrap());

    let mut other = event(3, "io.magentos.agent.created.v1", &account);
    other.data = json!({});
    assert!(!store.apply_account_event(&other).await.unwrap());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_account_event_without_an_account_is_refused(pool: PgPool) {
    let store = Store::new(pool);
    let mut broken = event(
        1,
        "io.magentos.account.provisioned.v1",
        &common::account("a"),
    );
    broken.data = json!({"id": "not-a-uuid"});

    assert!(matches!(
        store.apply_account_event(&broken).await,
        Err(StorageError::InvalidEvent(_))
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn users_share_display_names_but_not_emails(pool: PgPool) {
    let store = Store::new(pool);
    let first = common::user(&store, "alice").await;
    let mut twin = common::account("twin");
    twin.display_name = "alice".to_owned();
    let second = store.provision_user(&twin).await.unwrap();
    assert_eq!(
        (first.name.as_str(), second.name.as_str()),
        ("alice", "alice")
    );

    let mut clash = common::account("other");
    clash.email = first.email.clone();
    assert!(store.provision_user(&clash).await.is_err());
}
