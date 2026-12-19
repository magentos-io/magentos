//! Custom roles and role bindings: defining, giving, taking back, and what
//! the grants loaded from them allow.

use crate::common;

use common::{agent, project, store, user};
use magentos_contracts::{
    AgentId, CreateAgentRequest, CreateRoleBindingRequest, CreateRoleRequest,
    ListRoleBindingsQuery, OrganizationId, PredefinedRole, ProjectId, RoleId, RoleRef,
    UpdateRoleRequest, UserId, capability,
};
use magentos_domain::authorization::{GrantScope, Grants, Location};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

const ORGANIZATION: OrganizationId = OrganizationId(Uuid::nil());

fn reviewer() -> CreateRoleRequest {
    CreateRoleRequest {
        name: "reviewer".to_owned(),
        description: "Reviews changes.".to_owned(),
        permissions: vec![
            capability::CHANGE_REVIEW.to_owned(),
            capability::TASK_READ.to_owned(),
        ],
    }
}

fn custom_id(role: RoleRef) -> RoleId {
    match role {
        RoleRef::Custom(id) => id,
        RoleRef::Predefined(role) => panic!("{role:?} is not custom"),
    }
}

fn on_project(role: RoleRef, user: UserId, project: ProjectId) -> CreateRoleBindingRequest {
    CreateRoleBindingRequest {
        role,
        user_id: Some(user),
        group_id: None,
        organization_id: None,
        project_id: Some(project),
        agent_id: None,
    }
}

fn on_agent(role: RoleRef, user: UserId, agent: AgentId) -> CreateRoleBindingRequest {
    CreateRoleBindingRequest {
        role,
        user_id: Some(user),
        group_id: None,
        organization_id: None,
        project_id: None,
        agent_id: Some(agent),
    }
}

async fn owned_agent(store: &Store, project: ProjectId, owner: UserId, name: &str) -> AgentId {
    store
        .create_agent(
            project,
            CreateAgentRequest {
                name: name.to_owned(),
                ..CreateAgentRequest::default()
            },
            Some(owner),
            &format!("agent-{name}"),
        )
        .await
        .unwrap()
        .id
}

async fn grants_of(store: &Store, user: UserId) -> Grants {
    Grants::person(false, store.held_grants(user).await.unwrap())
}

fn at(project: ProjectId) -> Location {
    Location {
        organization: Some(ORGANIZATION),
        project: Some(project),
        agent: None,
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_predefined_roles_come_first_then_custom_roles_by_name(pool: PgPool) {
    let store = store(&pool).await;
    store.create_role(reviewer(), None, "role-1").await.unwrap();

    let roles = store.list_roles().await.unwrap();

    let names: Vec<&str> = roles.iter().map(|role| role.name.as_str()).collect();
    assert_eq!(names, ["viewer", "member", "admin", "owner", "reviewer"]);
    assert!(roles[..4].iter().all(|role| role.predefined));
    assert_eq!(
        roles[4].permissions,
        [capability::TASK_READ, capability::CHANGE_REVIEW],
        "stored in the order of USER_PERMISSIONS"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn defining_a_role_is_idempotent(pool: PgPool) {
    let store = store(&pool).await;

    let first = store.create_role(reviewer(), None, "role-1").await.unwrap();
    let replay = store.create_role(reviewer(), None, "role-1").await.unwrap();
    assert_eq!(first, replay);

    let mut other = reviewer();
    other.name = "other".to_owned();
    assert!(matches!(
        store.create_role(other, None, "role-1").await,
        Err(StorageError::IdempotencyKeyReused)
    ));
    assert!(matches!(
        store.create_role(reviewer(), None, "role-2").await,
        Err(StorageError::NameTaken)
    ));
    let mut invalid = reviewer();
    invalid.permissions = vec![capability::TASK_LEASE.to_owned()];
    assert!(matches!(
        store.create_role(invalid, None, "role-3").await,
        Err(StorageError::InvalidRequest(_))
    ));
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM change_log WHERE table_name = 'roles'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(logged, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_custom_role_allows_what_it_holds_now(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let role = store.create_role(reviewer(), None, "role").await.unwrap();
    let binding = store
        .create_role_binding(on_project(role.role, alice, app), None, "bind")
        .await
        .unwrap();
    assert_eq!(binding.role_name, "reviewer");

    let grants = grants_of(&store, alice).await;
    assert!(
        grants
            .allowing(capability::CHANGE_REVIEW, at(app))
            .is_some()
    );
    assert!(grants.allowing(capability::TASK_CREATE, at(app)).is_none());

    store
        .update_role(
            custom_id(role.role),
            UpdateRoleRequest {
                permissions: Some(vec![capability::TASK_CREATE.to_owned()]),
                ..UpdateRoleRequest::default()
            },
            None,
            "update",
        )
        .await
        .unwrap();

    let grants = grants_of(&store, alice).await;
    assert!(
        grants
            .allowing(capability::CHANGE_REVIEW, at(app))
            .is_none()
    );
    assert!(grants.allowing(capability::TASK_CREATE, at(app)).is_some());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_role_still_given_is_not_deleted(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let role = store.create_role(reviewer(), None, "role").await.unwrap();
    let id = custom_id(role.role);
    let binding = store
        .create_role_binding(on_project(role.role, alice, app), None, "bind")
        .await
        .unwrap();

    assert!(matches!(
        store.delete_role(id, None, "delete-1").await,
        Err(StorageError::RoleInUse)
    ));
    store
        .delete_role_binding(binding.id, None, "unbind")
        .await
        .unwrap();
    store.delete_role(id, None, "delete-2").await.unwrap();

    assert!(matches!(
        store.get_role(id).await,
        Err(StorageError::RoleNotFound)
    ));
    assert!(matches!(
        store.delete_role(id, None, "delete-3").await,
        Err(StorageError::RoleNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn giving_a_role_is_idempotent_and_happens_once(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let member = RoleRef::Predefined(PredefinedRole::Member);

    let first = store
        .create_role_binding(on_project(member, alice, app), None, "bind")
        .await
        .unwrap();
    let replay = store
        .create_role_binding(on_project(member, alice, app), None, "bind")
        .await
        .unwrap();
    assert_eq!(first, replay);
    assert!(matches!(
        store
            .create_role_binding(on_project(member, alice, app), None, "bind-again")
            .await,
        Err(StorageError::RoleBindingExists)
    ));
    assert!(matches!(
        store
            .create_role_binding(
                on_project(RoleRef::Predefined(PredefinedRole::Viewer), alice, app),
                None,
                "bind"
            )
            .await,
        Err(StorageError::IdempotencyKeyReused)
    ));
    assert!(matches!(
        store
            .create_role_binding(
                on_project(member, UserId(Uuid::new_v4()), app),
                None,
                "bind-nobody"
            )
            .await,
        Err(StorageError::UserNotFound)
    ));
    assert!(matches!(
        store
            .create_role_binding(
                on_project(RoleRef::Custom(RoleId(Uuid::new_v4())), alice, app),
                None,
                "bind-no-role"
            )
            .await,
        Err(StorageError::RoleNotFound)
    ));

    store
        .delete_role_binding(first.id, None, "unbind")
        .await
        .unwrap();
    assert!(store.held_grants(alice).await.unwrap().is_empty());
    assert!(matches!(
        store
            .delete_role_binding(first.id, None, "unbind-again")
            .await,
        Err(StorageError::RoleBindingNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_owner_shares_their_agent_and_only_an_owned_one(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let bob = user(&store, "bob").await.id;
    let app = project(&store, "app").await;
    let mine = owned_agent(&store, app, alice, "mine").await;
    let shared = agent(&store, app, "shared").await.agent_id;
    let member = RoleRef::Predefined(PredefinedRole::Member);

    assert!(matches!(
        store
            .create_role_binding(on_agent(member, bob, shared), None, "share-shared")
            .await,
        Err(StorageError::AgentNotOwned)
    ));
    let binding = store
        .create_role_binding(on_agent(member, bob, mine), Some(alice), "share")
        .await
        .unwrap();
    assert_eq!(binding.created_by, Some(alice));

    let grants = store.held_grants(bob).await.unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].scope, GrantScope::Agent(mine));
    let location = store.role_binding_location(binding.id).await.unwrap();
    assert_eq!(location.and_then(|location| location.agent), Some(mine));

    // Bob sees the binding; Carol, a stranger to the agent, does not.
    let carol = user(&store, "carol").await.id;
    let listed = |grants: Grants| {
        let store = store.clone();
        async move {
            store
                .list_role_bindings(
                    &ListRoleBindingsQuery::default(),
                    &grants.agent_reach(capability::CATALOG_READ, capability::AGENT_READ_ANY),
                )
                .await
                .unwrap()
                .len()
        }
    };
    assert_eq!(listed(grants_of(&store, bob).await).await, 1);
    assert_eq!(listed(grants_of(&store, alice).await).await, 1);
    assert_eq!(listed(grants_of(&store, carol).await).await, 0);
    assert_eq!(listed(Grants::person(true, vec![])).await, 1);

    let resources: Vec<Uuid> = sqlx::query_scalar(
        "SELECT unnest(resources) FROM change_log WHERE table_name = 'role_bindings'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(resources.contains(&mine.0), "filed under the agent");

    sqlx::query("DELETE FROM agents WHERE id = $1")
        .bind(mine.0)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.held_grants(bob).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_binding_request_finds_where_its_scope_sits(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let member = RoleRef::Predefined(PredefinedRole::Member);

    assert_eq!(
        store
            .binding_scope_location(&on_project(member, alice, app))
            .await
            .unwrap(),
        Some(at(app))
    );
    assert_eq!(
        store
            .binding_scope_location(&on_project(member, alice, ProjectId(Uuid::new_v4())))
            .await
            .unwrap(),
        None
    );
    let mut on_organization = on_project(member, alice, app);
    on_organization.project_id = None;
    on_organization.organization_id = Some(ORGANIZATION);
    assert_eq!(
        store
            .binding_scope_location(&on_organization)
            .await
            .unwrap(),
        Some(Location {
            organization: Some(ORGANIZATION),
            project: None,
            agent: None,
        })
    );
}
