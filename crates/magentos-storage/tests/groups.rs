//! Integration tests for nested groups against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    CreateGroupRequest, GroupId, GroupResponse, OrganizationId, ResourceKind, UserId,
};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

async fn organization(pool: &PgPool, name: &str) -> OrganizationId {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    OrganizationId(id)
}

async fn user(pool: &PgPool, name: &str) -> UserId {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, name) VALUES ($1, $2)")
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    UserId(id)
}

fn request(
    organization_id: OrganizationId,
    parent_group_id: Option<GroupId>,
    name: &str,
) -> CreateGroupRequest {
    CreateGroupRequest {
        organization_id,
        parent_group_id,
        name: name.to_owned(),
    }
}

async fn group(
    store: &Store,
    organization_id: OrganizationId,
    parent_group_id: Option<GroupId>,
    name: &str,
) -> GroupResponse {
    store
        .create_group(
            request(organization_id, parent_group_id, name),
            None,
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap()
}

async fn add(store: &Store, group_id: GroupId, user_id: UserId) {
    store
        .add_group_member(group_id, user_id, None, &Uuid::new_v4().to_string())
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn names_are_unique_among_siblings_only(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let other_org = organization(&pool, "other").await;
    let first = group(&store, org, None, "first").await;
    let second = group(&store, org, None, "second").await;

    group(&store, org, Some(first.id), "shared").await;
    group(&store, org, Some(second.id), "shared").await;
    group(&store, other_org, None, "first").await;

    for (parent, name) in [(None, "first"), (Some(first.id), "shared")] {
        let duplicate = store
            .create_group(
                request(org, parent, name),
                None,
                &Uuid::new_v4().to_string(),
            )
            .await;
        assert!(matches!(duplicate, Err(StorageError::GroupNameTaken)));
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn concurrent_duplicates_have_exactly_one_winner(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;

    let (left, right) = tokio::join!(
        store.create_group(request(org, None, "team"), None, "left"),
        store.create_group(request(org, None, "team"), None, "right"),
    );

    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    assert!(matches!(
        left.err().or(right.err()),
        Some(StorageError::GroupNameTaken)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_parent_must_exist_in_the_same_organization(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let other_org = organization(&pool, "other").await;
    let foreign = group(&store, other_org, None, "foreign").await;

    for parent in [foreign.id, GroupId(Uuid::new_v4())] {
        let result = store
            .create_group(
                request(org, Some(parent), "child"),
                None,
                &Uuid::new_v4().to_string(),
            )
            .await;
        assert!(matches!(result, Err(StorageError::GroupNotFound)));
    }

    let missing = store
        .create_group(
            request(OrganizationId(Uuid::new_v4()), None, "team"),
            None,
            "missing-organization",
        )
        .await;
    assert!(matches!(missing, Err(StorageError::OrganizationNotFound)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn creation_replays_and_rejects_key_reuse(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;

    let first = store
        .create_group(request(org, None, "team"), None, "key")
        .await
        .unwrap();
    let replay = store
        .create_group(request(org, None, "team"), None, "key")
        .await
        .unwrap();
    let reused = store
        .create_group(request(org, None, "other"), None, "key")
        .await;

    assert_eq!(first.id, replay.id);
    assert!(matches!(reused, Err(StorageError::IdempotencyKeyReused)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn members_can_include_nested_groups_without_duplicates(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let root = group(&store, org, None, "root").await;
    let child = group(&store, org, Some(root.id), "child").await;
    let grandchild = group(&store, org, Some(child.id), "grandchild").await;
    let direct = user(&pool, "direct").await;
    let nested = user(&pool, "nested").await;
    add(&store, root.id, direct).await;
    add(&store, grandchild.id, direct).await;
    add(&store, grandchild.id, nested).await;

    let only_direct = store
        .list_group_members(root.id, false, None)
        .await
        .unwrap();
    let everyone = store.list_group_members(root.id, true, None).await.unwrap();
    let below = store
        .list_group_members(child.id, true, None)
        .await
        .unwrap();

    assert_eq!(only_direct.len(), 1);
    assert_eq!(only_direct[0].id, direct);
    assert_eq!(everyone.len(), 2);
    assert_eq!(below.len(), 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn membership_changes_are_repeatable_and_checked(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let team = group(&store, org, None, "team").await;
    let member = user(&pool, "member").await;

    let first = store
        .add_group_member(team.id, member, None, "first")
        .await
        .unwrap();
    let second = store
        .add_group_member(team.id, member, None, "second")
        .await
        .unwrap();
    assert_eq!(first.created_at, second.created_at);

    let added: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE event_type='io.magentos.group.member_added.v1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(added, 1);

    let unknown_user = store
        .add_group_member(team.id, UserId(Uuid::new_v4()), None, "unknown-user")
        .await;
    assert!(matches!(unknown_user, Err(StorageError::UserNotFound)));
    let unknown_group = store
        .add_group_member(GroupId(Uuid::new_v4()), member, None, "unknown-group")
        .await;
    assert!(matches!(unknown_group, Err(StorageError::GroupNotFound)));

    store
        .remove_group_member(team.id, member, None, "remove")
        .await
        .unwrap();
    let again = store
        .remove_group_member(team.id, member, None, "remove-again")
        .await;
    assert!(matches!(again, Err(StorageError::GroupMemberNotFound)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn lists_filter_by_organization_parent_and_direct_member(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let other_org = organization(&pool, "other").await;
    let root = group(&store, org, None, "root").await;
    let child = group(&store, org, Some(root.id), "child").await;
    group(&store, other_org, None, "elsewhere").await;
    let member = user(&pool, "member").await;
    add(&store, child.id, member).await;

    let in_org = store
        .list_groups(Some(org), None, None, None)
        .await
        .unwrap();
    let children = store
        .list_groups(None, Some(root.id), None, None)
        .await
        .unwrap();
    let joined = store
        .list_groups(None, None, Some(member), None)
        .await
        .unwrap();

    assert_eq!(in_org.len(), 2);
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].id, child.id);
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].id, child.id);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_a_group_requires_force_when_it_has_dependents(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let root = group(&store, org, None, "root").await;
    let child = group(&store, org, Some(root.id), "child").await;
    let grandchild = group(&store, org, Some(child.id), "grandchild").await;
    let sibling = group(&store, org, None, "sibling").await;
    let member = user(&pool, "member").await;
    add(&store, grandchild.id, member).await;
    add(&store, sibling.id, member).await;

    let blocked = store.delete_group(root.id, false, "blocked").await;
    assert!(matches!(blocked, Err(StorageError::ResourceHasDependents)));
    let blocked = store
        .delete_group(sibling.id, false, "blocked-member")
        .await;
    assert!(matches!(blocked, Err(StorageError::ResourceHasDependents)));

    store.delete_group(root.id, true, "forced").await.unwrap();

    for id in [root.id, child.id, grandchild.id] {
        assert!(matches!(
            store.get_group(id).await,
            Err(StorageError::GroupNotFound)
        ));
    }
    assert_eq!(
        store
            .list_groups(None, None, Some(member), None)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_a_user_only_removes_their_memberships(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let team = group(&store, org, None, "team").await;
    let member = user(&pool, "member").await;
    add(&store, team.id, member).await;

    store.delete_user(member, false, "delete").await.unwrap();

    assert!(store.get_group(team.id).await.is_ok());
    assert!(
        store
            .list_group_members(team.id, false, None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_an_organization_is_gated_on_its_groups(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let root = group(&store, org, None, "root").await;
    let child = group(&store, org, Some(root.id), "child").await;

    let blocked = store.delete_organization(org, false, "blocked").await;
    assert!(matches!(blocked, Err(StorageError::ResourceHasDependents)));

    store
        .delete_organization(org, true, "forced")
        .await
        .unwrap();

    assert!(matches!(
        store.get_group(child.id).await,
        Err(StorageError::GroupNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_tree_shows_nested_groups_below_the_organization(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let root = group(&store, org, None, "root").await;
    let child = group(&store, org, Some(root.id), "child").await;

    let tree = store
        .resource_tree(ResourceKind::Organization, org.0)
        .await
        .unwrap();

    assert_eq!(tree.root.children.len(), 1);
    assert_eq!(tree.root.children[0].id, root.id.0);
    assert_eq!(tree.root.children[0].children[0].id, child.id.0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_acting_user_is_recorded_on_audit_events(pool: PgPool) {
    let store = Store::new(pool.clone());
    let org = organization(&pool, "org").await;
    let actor = user(&pool, "actor").await;

    let created = store
        .create_group(request(org, None, "team"), Some(actor), "key")
        .await
        .unwrap();

    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM events WHERE aggregate_id=$1 AND event_type='io.magentos.group.created.v1'",
    )
    .bind(created.id.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(payload["actor"], actor.0.to_string());
    assert_eq!(payload["name"], "team");
}
