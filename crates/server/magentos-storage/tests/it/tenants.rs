//! Integration tests for tenants and the scope chain that starts at one.

use magentos_contracts::{CreateTenantRequest, Scope, ScopeRef, TenantId};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

fn request(slug: &str) -> CreateTenantRequest {
    CreateTenantRequest {
        slug: slug.to_owned(),
        name: format!("tenant {slug}"),
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_default_tenant_exists_and_holds_old_organizations(pool: PgPool) {
    let store = Store::new(pool.clone());
    let listed = store.list_tenants().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].slug, "default");

    let organization = Uuid::new_v4();
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'acme')")
        .bind(organization)
        .execute(&pool)
        .await
        .unwrap();
    let chain = store
        .scope_chain(ScopeRef::organization(organization))
        .await
        .unwrap();
    assert_eq!(chain.0[0], ScopeRef::TENANT, "the default tenant has no id");
    assert_eq!(chain.target(), ScopeRef::organization(organization));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn creating_a_tenant_replays_and_refuses_a_reused_key(pool: PgPool) {
    let store = Store::new(pool);
    let first = store.create_tenant(request("acme"), "t-1").await.unwrap();
    let replay = store.create_tenant(request("acme"), "t-1").await.unwrap();
    assert_eq!(first.id, replay.id);

    let reused = store.create_tenant(request("other"), "t-1").await;
    assert!(matches!(reused, Err(StorageError::IdempotencyKeyReused)));
    assert_eq!(store.get_tenant(first.id).await.unwrap().slug, "acme");
    assert!(matches!(
        store.get_tenant(TenantId(Uuid::new_v4())).await,
        Err(StorageError::TenantNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_bad_slug_is_refused(pool: PgPool) {
    let store = Store::new(pool);
    for slug in ["Acme", "-a", "a b", ""] {
        assert!(matches!(
            store.create_tenant(request(slug), "k").await,
            Err(StorageError::InvalidRequest(_))
        ));
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn chains_end_at_the_right_level_for_every_scope(pool: PgPool) {
    let store = Store::new(pool.clone());
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, name) VALUES ($1, 'ana')")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let chain = store.scope_chain(ScopeRef::user(user)).await.unwrap();
    let levels: Vec<Scope> = chain.0.iter().map(|node| node.scope).collect();
    assert_eq!(levels, [Scope::Tenant, Scope::User]);
    assert!(chain.is_well_formed());

    let missing = store.scope_chain(ScopeRef::agent(Uuid::new_v4())).await;
    assert!(matches!(missing, Err(StorageError::AgentNotFound)));
}
