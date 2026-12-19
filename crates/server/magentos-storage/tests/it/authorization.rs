//! The facts authorization decides from: the roles a person holds through
//! their bindings, their groups, and the projects and agents they own, and
//! where tasks, agents, and their work sit.

use crate::common;

use std::time::Duration;

use common::{agent, project, store, task, user};
use magentos_contracts::{
    ActivityReport, AgentId, AgentPrincipal, ClaimTaskRequest, CreateAgentRequest,
    CreateGroupRequest, CreateProjectRequest, GroupId, LivePhase, OrganizationId, PredefinedRole,
    ProjectId, ProjectOwner, ReportAttemptRequest, RoleBindingId, UserId, capability,
};
use magentos_domain::authorization::{GrantScope, GrantSource, Grants, Location, Role};
use magentos_storage::Store;
use sqlx::PgPool;
use uuid::Uuid;

const ORGANIZATION: OrganizationId = OrganizationId(Uuid::nil());

async fn group(store: &Store, parent: Option<GroupId>, name: &str) -> GroupId {
    store
        .create_group(
            CreateGroupRequest {
                organization_id: ORGANIZATION,
                parent_group_id: parent,
                name: name.to_owned(),
            },
            None,
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap()
        .id
}

/// Binds `role` to a user or a group on an organization or a project,
/// writing the row so that the schema's own checks are what is tested.
async fn bind(
    pool: &PgPool,
    subject: (Option<UserId>, Option<GroupId>),
    role: &str,
    scope: (Option<OrganizationId>, Option<ProjectId>),
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO role_bindings (id, user_id, group_id, role, organization_id, project_id)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(subject.0.map(|user| user.0))
    .bind(subject.1.map(|group| group.0))
    .bind(role)
    .bind(scope.0.map(|organization| organization.0))
    .bind(scope.1.map(|project| project.0))
    .execute(pool)
    .await
    .unwrap();
    id
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_person_holds_nothing_until_bound(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;

    assert!(store.held_grants(alice).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_project_owner_holds_owner_on_it(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let theirs = store
        .create_project(
            CreateProjectRequest {
                name: "theirs".to_owned(),
                owner: ProjectOwner::User(alice),
            },
            "project-theirs",
        )
        .await
        .unwrap()
        .id;

    let grants = store.held_grants(alice).await.unwrap();

    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].role, Role::Predefined(PredefinedRole::Owner));
    assert_eq!(grants[0].scope, GrantScope::Project(theirs));
    assert_eq!(grants[0].source, GrantSource::ProjectOwner);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn bindings_reach_people_directly_and_through_groups_and_their_parents(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let bob = user(&store, "bob").await.id;
    let app = project(&store, "app").await;
    let engineering = group(&store, None, "engineering").await;
    let backend = group(&store, Some(engineering), "backend").await;
    store
        .add_group_member(backend, alice, None, "member-alice")
        .await
        .unwrap();
    let direct = bind(&pool, (Some(alice), None), "viewer", (None, Some(app))).await;
    let inherited = bind(
        &pool,
        (None, Some(engineering)),
        "member",
        (Some(ORGANIZATION), None),
    )
    .await;

    let mut grants = store.held_grants(alice).await.unwrap();
    grants.sort_by_key(|grant| matches!(grant.scope, GrantScope::Organization(_)));

    assert_eq!(grants.len(), 2);
    assert_eq!(grants[0].scope, GrantScope::Project(app));
    assert_eq!(
        grants[0].source,
        GrantSource::Binding(RoleBindingId(direct))
    );
    assert_eq!(grants[1].role, Role::Predefined(PredefinedRole::Member));
    assert_eq!(grants[1].scope, GrantScope::Organization(ORGANIZATION));
    assert_eq!(
        grants[1].source,
        GrantSource::Binding(RoleBindingId(inherited))
    );
    assert!(store.held_grants(bob).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_organization_grant_lets_a_person_watch_its_tasks(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let work = task(&store, app, "work").await;
    bind(
        &pool,
        (Some(alice), None),
        "member",
        (Some(ORGANIZATION), None),
    )
    .await;

    let location = store.task_location(work).await.unwrap().unwrap();
    let grants = Grants::person(false, store.held_grants(alice).await.unwrap());

    assert_eq!(
        location,
        Location {
            organization: Some(ORGANIZATION),
            project: Some(app),
            agent: None,
        }
    );
    assert!(
        grants
            .allowing(capability::ATTEMPT_WATCH, location)
            .is_some()
    );
    assert!(
        grants
            .allowing(capability::CHANGE_REVIEW, location)
            .is_none()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_sits_in_its_project(pool: PgPool) {
    let store = store(&pool).await;
    let app = project(&store, "app").await;
    let worker = agent(&store, app, "worker").await;

    assert_eq!(
        store.agent_location(worker.agent_id).await.unwrap(),
        Some(Location {
            organization: Some(ORGANIZATION),
            project: Some(app),
            agent: None,
        })
    );
    assert_eq!(
        store.agent_location(AgentId(Uuid::new_v4())).await.unwrap(),
        None
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_binding_names_one_subject_and_one_scope_once(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let insert = |subject: (Option<UserId>, Option<GroupId>),
                  role: &'static str,
                  scope: (Option<OrganizationId>, Option<ProjectId>)| {
        sqlx::query(
            "INSERT INTO role_bindings (id, user_id, group_id, role, organization_id, project_id)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::new_v4())
        .bind(subject.0.map(|user| user.0))
        .bind(subject.1.map(|group| group.0))
        .bind(role)
        .bind(scope.0.map(|organization| organization.0))
        .bind(scope.1.map(|project| project.0))
        .execute(&pool)
    };

    assert!(
        insert((None, None), "viewer", (None, Some(app)))
            .await
            .is_err()
    );
    assert!(
        insert(
            (Some(alice), None),
            "viewer",
            (Some(ORGANIZATION), Some(app))
        )
        .await
        .is_err()
    );
    assert!(
        insert((Some(alice), None), "root", (None, Some(app)))
            .await
            .is_err()
    );
    insert((Some(alice), None), "viewer", (None, Some(app)))
        .await
        .unwrap();
    assert!(
        insert((Some(alice), None), "viewer", (None, Some(app)))
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_a_project_deletes_its_bindings(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    bind(&pool, (Some(alice), None), "admin", (None, Some(app))).await;

    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(app.0)
        .execute(&pool)
        .await
        .unwrap();

    assert!(store.held_grants(alice).await.unwrap().is_empty());
}

/// An agent `owner` registers in `project`.
async fn owned_agent(
    store: &Store,
    project: ProjectId,
    owner: UserId,
    name: &str,
) -> AgentPrincipal {
    let agent = store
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
        .unwrap();
    assert_eq!(agent.owner_id, Some(owner));
    AgentPrincipal {
        agent_id: agent.id,
        project_id: project,
    }
}

/// Claims `task` for `agent` and reports once, so that the attempt is live.
async fn work_on(store: &Store, agent: AgentPrincipal, task: magentos_contracts::TaskId) {
    let lease = store
        .claim_task(
            task,
            agent,
            ClaimTaskRequest::default(),
            &format!("claim-{}", task.0),
        )
        .await
        .unwrap();
    store
        .report_attempt(
            agent,
            task,
            &ReportAttemptRequest {
                lease_epoch: lease.lease_epoch,
                activity: ActivityReport {
                    phase: LivePhase::Harness,
                    round: 0,
                    input_tokens: 0,
                    output_tokens: 0,
                },
                lines: Vec::new(),
                delivered: Vec::new(),
            },
        )
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_person_who_registers_an_agent_owns_it(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let mine = owned_agent(&store, app, alice, "mine").await;
    let shared = agent(&store, app, "shared").await;

    let grants = store.held_grants(alice).await.unwrap();

    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].scope, GrantScope::Agent(mine.agent_id));
    assert_eq!(grants[0].source, GrantSource::AgentOwner);
    assert_eq!(
        store.agent_location(mine.agent_id).await.unwrap(),
        Some(Location {
            organization: Some(ORGANIZATION),
            project: Some(app),
            agent: Some(mine.agent_id),
        })
    );
    assert_eq!(
        store
            .agent_location(shared.agent_id)
            .await
            .unwrap()
            .and_then(|location| location.agent),
        None,
        "an agent the operator registers belongs to no one"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_work_of_an_owned_agent_is_its_owners(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let bob = user(&store, "bob").await.id;
    let app = project(&store, "app").await;
    bind(&pool, (Some(bob), None), "member", (None, Some(app))).await;
    let mine = owned_agent(&store, app, alice, "mine").await;
    let shared = agent(&store, app, "shared").await;
    let private_work = task(&store, app, "private").await;
    let shared_work = task(&store, app, "shared").await;
    let waiting = task(&store, app, "waiting").await;
    work_on(&store, mine, private_work).await;
    work_on(&store, shared, shared_work).await;

    let private_place = store
        .attempt_location(private_work, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(private_place.agent, Some(mine.agent_id));
    assert_eq!(
        store
            .attempt_location(private_work, Some(1))
            .await
            .unwrap()
            .unwrap()
            .agent,
        Some(mine.agent_id)
    );
    assert_eq!(
        store
            .attempt_location(private_work, Some(9))
            .await
            .unwrap()
            .unwrap()
            .agent,
        None,
        "an attempt that never was is no one's"
    );
    let shared_place = store
        .attempt_location(shared_work, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(shared_place.agent, None);
    assert_eq!(
        store
            .attempt_location(waiting, None)
            .await
            .unwrap()
            .unwrap()
            .agent,
        None
    );

    let alice_grants = Grants::person(false, store.held_grants(alice).await.unwrap());
    let bob_grants = Grants::person(false, store.held_grants(bob).await.unwrap());
    assert!(
        alice_grants
            .allowing(capability::ATTEMPT_STEER, private_place)
            .is_some()
    );
    assert!(
        bob_grants
            .allowing(capability::ATTEMPT_WATCH, private_place)
            .is_none()
    );
    assert!(
        bob_grants
            .allowing(capability::ATTEMPT_WATCH, shared_place)
            .is_some()
    );

    let hour = Duration::from_secs(3600);
    let live = |grants: Grants| {
        let store = store.clone();
        async move {
            let mut tasks: Vec<_> = store
                .list_live_attempts(
                    &grants.agent_reach(capability::ATTEMPT_WATCH, capability::AGENT_READ_ANY),
                    hour,
                )
                .await
                .unwrap()
                .into_iter()
                .map(|attempt| attempt.task_id)
                .collect();
            tasks.sort_by_key(|task| task.0);
            tasks
        }
    };
    let mut both = vec![private_work, shared_work];
    both.sort_by_key(|task| task.0);
    assert_eq!(live(alice_grants.clone()).await, vec![private_work]);
    assert_eq!(live(bob_grants).await, vec![shared_work]);
    assert_eq!(live(Grants::person(true, vec![])).await, both);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_person_who_owns_agents_is_deleted_only_with_them(pool: PgPool) {
    let store = store(&pool).await;
    let alice = user(&store, "alice").await.id;
    let app = project(&store, "app").await;
    let mine = owned_agent(&store, app, alice, "mine").await;

    assert!(matches!(
        store.delete_user(alice, false, "delete-alice").await,
        Err(magentos_storage::StorageError::ResourceHasDependents)
    ));
    store
        .delete_user(alice, true, "delete-alice-forced")
        .await
        .unwrap();

    assert_eq!(store.agent_location(mine.agent_id).await.unwrap(), None);
}
