//! Integration tests for transactional commands against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentId, AgentPrincipal, ClaimTaskRequest, ConnectionId, CreateProjectRequest,
    CreateRepositoryRequest, CreateTaskRequest, OrganizationId, ProjectOwner, ReleaseTaskRequest,
    RenewTaskRequest, RepositoryId, ResourceKind, SetRepositoryConnectionRequest,
    TaskExternalLinkRequest, TaskId,
};
use magentos_domain::TaskStatus;
use magentos_storage::{StorageError, Store, TaskListFilter};
use sqlx::PgPool;
use uuid::Uuid;

fn project(name: &str) -> CreateProjectRequest {
    CreateProjectRequest {
        name: name.to_owned(),
        owner: ProjectOwner::Organization(OrganizationId(Uuid::nil())),
    }
}

async fn ensure_project_owner(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO organizations (id, name) VALUES ($1, $2)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(Uuid::nil())
    .bind("test-organization")
    .execute(pool)
    .await
    .unwrap();
}

fn claim() -> ClaimTaskRequest {
    ClaimTaskRequest {
        requested_lease_seconds: Some(60),
    }
}

/// The agent `agent_id`, authenticated for the project of `task_id`.
async fn principal(store: &Store, task_id: TaskId, agent_id: Uuid) -> AgentPrincipal {
    AgentPrincipal {
        agent_id: AgentId(agent_id),
        project_id: store.get_task(task_id, None).await.unwrap().project_id,
    }
}

async fn seed_task(store: &Store) -> TaskId {
    let project = store
        .create_project(project("seed"), "seed-project")
        .await
        .unwrap();
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id: project.id,
                name: "repo".to_owned(),
                git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            "seed-repository",
        )
        .await
        .unwrap();
    store
        .create_task(
            CreateTaskRequest {
                repository_id: repository.id,
                title: "seed task".to_owned(),
                base_sha: "a".repeat(40),
                description: None,
                priority: None,
                external_link: None,
            },
            "seed-task",
        )
        .await
        .unwrap()
        .id
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_create_replays_the_original_result(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;

    let first = store
        .create_project(project("alpha"), "key-1")
        .await
        .unwrap();
    let second = store
        .create_project(project("alpha"), "key-1")
        .await
        .unwrap();

    assert_eq!(first.id, second.id);
    assert_eq!(first.created_at, second.created_at);
    assert_eq!(count(&pool, "SELECT count(*) FROM projects").await, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM events").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn key_reuse_with_different_input_is_rejected(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    store
        .create_project(project("alpha"), "key-1")
        .await
        .unwrap();

    let error = store
        .create_project(project("beta"), "key-1")
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::IdempotencyKeyReused));
    assert_eq!(count(&pool, "SELECT count(*) FROM projects").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_same_key_is_independent_across_operations(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;

    let project = store
        .create_project(project("alpha"), "shared")
        .await
        .unwrap();
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id: project.id,
                name: "repo".to_owned(),
                git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            "shared",
        )
        .await;

    assert!(repository.is_ok());
}

#[sqlx::test(migrations = "../../migrations")]
async fn force_deleting_a_project_removes_its_owned_context_and_keeps_audit_events(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let project = store
        .create_project(project("force-delete"), "force-project")
        .await
        .unwrap();
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id: project.id,
                name: "force-repo".to_owned(),
                git_remote_url: "https://example.com/force.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            "force-repository",
        )
        .await
        .unwrap();
    store
        .create_task(
            CreateTaskRequest {
                repository_id: repository.id,
                title: "force task".to_owned(),
                base_sha: "b".repeat(40),
                description: None,
                priority: None,
                external_link: None,
            },
            "force-task",
        )
        .await
        .unwrap();

    assert!(matches!(
        store
            .delete_project(project.id, false, "delete-rejected")
            .await,
        Err(StorageError::ResourceHasDependents)
    ));
    let deleted = store
        .delete_project(project.id, true, "delete-forced")
        .await
        .unwrap();

    assert_eq!(deleted.resource, ResourceKind::Project);
    assert!(deleted.forced);
    assert_eq!(count(&pool, "SELECT count(*) FROM projects").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM repositories").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM events").await, 4);
}

#[sqlx::test(migrations = "../../migrations")]
async fn resource_trees_follow_project_repository_task_ownership(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let project = store
        .create_project(project("tree"), "tree-project")
        .await
        .unwrap();
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id: project.id,
                name: "tree-repo".to_owned(),
                git_remote_url: "https://example.com/tree.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            "tree-repository",
        )
        .await
        .unwrap();
    let task = store
        .create_task(
            CreateTaskRequest {
                repository_id: repository.id,
                title: "tree task".to_owned(),
                base_sha: "c".repeat(40),
                description: None,
                priority: None,
                external_link: None,
            },
            "tree-task",
        )
        .await
        .unwrap();

    let tree = store
        .resource_tree(ResourceKind::Project, project.id.0)
        .await
        .unwrap();
    assert_eq!(tree.root.id, project.id.0);
    assert_eq!(tree.root.children[0].id, repository.id.0);
    assert_eq!(tree.root.children[0].children[0].id, task.id.0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_calls_with_one_key_create_one_record(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;

    let calls: Vec<_> = (0..6)
        .map(|_| {
            let store = store.clone();
            tokio::spawn(async move { store.create_project(project("alpha"), "race").await })
        })
        .collect();

    let mut ids = Vec::new();
    for call in calls {
        ids.push(call.await.unwrap().unwrap().id);
    }

    assert!(ids.windows(2).all(|pair| pair[0] == pair[1]));
    assert_eq!(count(&pool, "SELECT count(*) FROM projects").await, 1);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM idempotency_keys").await,
        1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn expired_keys_are_discarded_and_the_command_runs_again(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let first = store
        .create_project(project("alpha"), "key-1")
        .await
        .unwrap();
    sqlx::query("UPDATE idempotency_keys SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();

    let second = store
        .create_project(project("beta"), "key-1")
        .await
        .unwrap();

    assert_ne!(first.id, second.id);
    assert_eq!(count(&pool, "SELECT count(*) FROM projects").await, 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_claim_replays_the_same_lease(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();

    let first = store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();
    let second = store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    assert_eq!(first.lease_epoch, 1);
    assert_eq!(first.lease_epoch, second.lease_epoch);
    assert_eq!(first.expires_at, second.expires_at);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rejected_claim_leaves_no_idempotency_record(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();
    let keys_before = count(&pool, "SELECT count(*) FROM idempotency_keys").await;

    let error = store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskAlreadyClaimed));
    assert_eq!(
        count(&pool, "SELECT count(*) FROM idempotency_keys").await,
        keys_before
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn commands_append_ordered_events_and_outbox_rows(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let events: Vec<(i64, String)> = sqlx::query_as(
        "SELECT sequence, event_type FROM events
         WHERE aggregate_type = 'task' AND aggregate_id = $1 ORDER BY sequence",
    )
    .bind(task_id.0)
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(
        events,
        vec![
            (1, "io.magentos.task.created.v1".to_owned()),
            (2, "io.magentos.task.claimed.v1".to_owned()),
        ]
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM outbox WHERE published_at IS NULL"
        )
        .await,
        count(&pool, "SELECT count(*) FROM events").await
    );
}

/// Creates a project and a repository without a connection.
async fn seed_repository(
    store: &Store,
    label: &str,
) -> (magentos_contracts::ProjectId, RepositoryId) {
    let project = store
        .create_project(project(label), &format!("{label}-project"))
        .await
        .unwrap();
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id: project.id,
                name: "repo".to_owned(),
                git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            &format!("{label}-repository"),
        )
        .await
        .unwrap();
    (project.id, repository.id)
}

/// Inserts a public generic-Git connection owned by `project_id`.
async fn seed_connection(
    pool: &PgPool,
    project_id: magentos_contracts::ProjectId,
    name: &str,
) -> ConnectionId {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO connections (id, project_id, provider, auth_method, name, status)
         VALUES ($1, $2, 'generic_git', 'public', $3, 'active')",
    )
    .bind(id)
    .bind(project_id.0)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    ConnectionId(id)
}

fn task_request(
    repository_id: RepositoryId,
    link: Option<TaskExternalLinkRequest>,
) -> CreateTaskRequest {
    CreateTaskRequest {
        repository_id,
        title: "task".to_owned(),
        base_sha: "a".repeat(40),
        description: None,
        priority: None,
        external_link: link,
    }
}

fn link(connection_id: ConnectionId, external_id: &str) -> TaskExternalLinkRequest {
    TaskExternalLinkRequest {
        connection_id,
        external_id: external_id.to_owned(),
        url: None,
    }
}

fn renew(lease_epoch: i64) -> RenewTaskRequest {
    RenewTaskRequest {
        lease_epoch,
        requested_lease_seconds: Some(60),
    }
}

fn release(lease_epoch: i64) -> ReleaseTaskRequest {
    ReleaseTaskRequest { lease_epoch }
}

async fn expire_lease(pool: &PgPool, task_id: TaskId) {
    sqlx::query(
        "UPDATE leases SET expires_at = now() - interval '1 second' WHERE resource_id = $1",
    )
    .bind(task_id.0)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn forcing_the_delete_of_a_leased_task_removes_it_and_its_lease(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let refused = store
        .delete_task(task_id, false, "delete-1")
        .await
        .unwrap_err();
    let deleted = store.delete_task(task_id, true, "delete-2").await.unwrap();

    assert!(matches!(refused, StorageError::ResourceHasDependents));
    assert!(deleted.forced);
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM leases").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_task_needs_an_existing_repository(pool: PgPool) {
    let store = Store::new(pool.clone());

    let error = store
        .create_task(task_request(RepositoryId(Uuid::new_v4()), None), "task-1")
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::RepositoryNotFound));
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_tracker_link_records_the_connection_provider(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let (project_id, repository_id) = seed_repository(&store, "alpha").await;
    let connection_id = seed_connection(&pool, project_id, "tracker").await;

    let task = store
        .create_task(
            task_request(repository_id, Some(link(connection_id, "PROJ-1"))),
            "task-1",
        )
        .await
        .unwrap();

    let detail = store.get_task(task.id, None).await.unwrap();
    let external = detail.external_link.unwrap();
    assert_eq!(external.provider, "generic_git");
    assert_eq!(external.connection_id, connection_id);
    assert_eq!(external.external_id, "PROJ-1");
    assert_eq!(detail.project_id, project_id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_tracker_link_needs_a_connection_the_project_may_use(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let (_, repository_id) = seed_repository(&store, "alpha").await;
    let (other_project, _) = seed_repository(&store, "beta").await;
    let foreign = seed_connection(&pool, other_project, "foreign").await;

    let error = store
        .create_task(
            task_request(repository_id, Some(link(foreign, "PROJ-1"))),
            "task-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::ConnectionNotUsable));
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_ticket_links_to_one_task_only(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let (project_id, repository_id) = seed_repository(&store, "alpha").await;
    let connection_id = seed_connection(&pool, project_id, "tracker").await;
    store
        .create_task(
            task_request(repository_id, Some(link(connection_id, "PROJ-1"))),
            "task-1",
        )
        .await
        .unwrap();

    let error = store
        .create_task(
            task_request(repository_id, Some(link(connection_id, "PROJ-1"))),
            "task-2",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::ExternalTicketAlreadyLinked));
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unexpired_lease_blocks_its_own_holder(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let error = store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskAlreadyClaimed));
}

#[sqlx::test(migrations = "../../migrations")]
async fn competing_claims_have_exactly_one_winner(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;

    let calls: Vec<_> = (0..8)
        .map(|index| {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .claim_task(
                        task_id,
                        principal(&store, task_id, Uuid::new_v4()).await,
                        claim(),
                        &format!("claim-{index}"),
                    )
                    .await
            })
        })
        .collect();

    let mut winners = 0;
    for call in calls {
        match call.await.unwrap() {
            Ok(_) => winners += 1,
            Err(error) => assert!(matches!(error, StorageError::TaskAlreadyClaimed)),
        }
    }

    assert_eq!(winners, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn renewing_extends_the_lease_and_keeps_the_epoch(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    let claimed = store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let renewed = store
        .renew_task(
            task_id,
            principal(&store, task_id, agent).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap();

    assert_eq!(renewed.lease_epoch, claimed.lease_epoch);
    assert!(renewed.expires_at >= claimed.expires_at);
    assert_eq!(renewed.status, "claimed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_renew_replays_the_same_result(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let first = store
        .renew_task(
            task_id,
            principal(&store, task_id, agent).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap();
    let second = store
        .renew_task(
            task_id,
            principal(&store, task_id, agent).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap();

    assert_eq!(first.expires_at, second.expires_at);
    let events = count(
        &pool,
        "SELECT count(*) FROM events WHERE event_type = 'io.magentos.task.lease_renewed.v1'",
    )
    .await;
    assert_eq!(events, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_superseded_epoch_cannot_renew_or_release(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let first_agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, first_agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();
    expire_lease(&pool, task_id).await;
    let second = store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap();
    assert_eq!(second.lease_epoch, 2);

    let renewed = store
        .renew_task(
            task_id,
            principal(&store, task_id, first_agent).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap_err();
    let released = store
        .release_task(
            task_id,
            principal(&store, task_id, first_agent).await,
            release(1),
            "release-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(renewed, StorageError::StaleLeaseEpoch));
    assert!(matches!(released, StorageError::StaleLeaseEpoch));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expired_lease_cannot_be_renewed(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();
    expire_lease(&pool, task_id).await;

    let error = store
        .renew_task(
            task_id,
            principal(&store, task_id, agent).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::LeaseExpired));
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_the_holder_can_renew_or_release(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let renewed = store
        .renew_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap_err();
    let released = store
        .release_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            release(1),
            "release-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(renewed, StorageError::LeaseNotHeld));
    assert!(matches!(released, StorageError::LeaseNotHeld));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_unclaimed_task_has_no_lease_to_renew_or_release(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;

    let renewed = store
        .renew_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            renew(1),
            "renew-1",
        )
        .await
        .unwrap_err();
    let released = store
        .release_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            release(1),
            "release-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(renewed, StorageError::LeaseNotHeld));
    assert!(matches!(released, StorageError::LeaseNotHeld));
}

#[sqlx::test(migrations = "../../migrations")]
async fn releasing_keeps_the_epoch_so_the_next_claim_continues_it(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let released = store
        .release_task(
            task_id,
            principal(&store, task_id, agent).await,
            release(1),
            "release-1",
        )
        .await
        .unwrap();
    let reclaimed = store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap();

    assert_eq!(released.status, TaskStatus::Ready.as_str());
    assert_eq!(reclaimed.lease_epoch, 2);
    let renewed = store
        .renew_task(
            task_id,
            principal(&store, task_id, agent).await,
            renew(1),
            "renew-late",
        )
        .await
        .unwrap_err();
    assert!(matches!(renewed, StorageError::StaleLeaseEpoch));
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_release_replays_the_first_outcome(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();
    let first = store
        .release_task(
            task_id,
            principal(&store, task_id, agent).await,
            release(1),
            "release-1",
        )
        .await
        .unwrap();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap();

    let second = store
        .release_task(
            task_id,
            principal(&store, task_id, agent).await,
            release(1),
            "release-1",
        )
        .await
        .unwrap();

    assert_eq!(first.version, second.version);
    assert_eq!(second.status, "ready");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_retry_budget_limits_how_often_a_task_is_claimed(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    sqlx::query("UPDATE tasks SET max_attempts = 2 WHERE id = $1")
        .bind(task_id.0)
        .execute(&pool)
        .await
        .unwrap();
    for attempt in 1..=2 {
        let agent = Uuid::new_v4();
        let lease = store
            .claim_task(
                task_id,
                principal(&store, task_id, agent).await,
                claim(),
                &format!("claim-{attempt}"),
            )
            .await
            .unwrap();
        store
            .release_task(
                task_id,
                principal(&store, task_id, agent).await,
                release(lease.lease_epoch),
                &format!("release-{attempt}"),
            )
            .await
            .unwrap();
    }

    let error = store
        .claim_task(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            claim(),
            "claim-3",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::RetryBudgetExhausted));
}

#[sqlx::test(migrations = "../../migrations")]
async fn listing_filters_by_repository_and_status(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let (_, first_repository) = seed_repository(&store, "alpha").await;
    let (_, second_repository) = seed_repository(&store, "beta").await;
    let ready = store
        .create_task(task_request(first_repository, None), "task-1")
        .await
        .unwrap();
    let claimed = store
        .create_task(task_request(first_repository, None), "task-2")
        .await
        .unwrap();
    store
        .create_task(task_request(second_repository, None), "task-3")
        .await
        .unwrap();
    store
        .claim_task(
            claimed.id,
            principal(&store, claimed.id, Uuid::new_v4()).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let list = |filter: TaskListFilter| {
        let store = store.clone();
        async move { store.list_tasks(None, &filter).await.unwrap() }
    };
    let in_repository = list(TaskListFilter {
        repository_id: Some(first_repository),
        ..TaskListFilter::default()
    })
    .await;
    let only_ready = list(TaskListFilter {
        repository_id: Some(first_repository),
        status: Some(TaskStatus::Ready),
        ..TaskListFilter::default()
    })
    .await;
    let first_page = list(TaskListFilter {
        limit: Some(2),
        ..TaskListFilter::default()
    })
    .await;

    assert_eq!(in_repository.tasks.len(), 2);
    assert!(
        in_repository.next.is_none(),
        "nothing follows the last page"
    );
    assert_eq!(only_ready.tasks.len(), 1);
    assert_eq!(only_ready.tasks[0].task.id, ready.id);
    assert_eq!(first_page.tasks.len(), 2);

    // The next page starts after the first, with nothing repeated or skipped.
    let second_page = list(TaskListFilter {
        after: first_page.next,
        ..TaskListFilter::default()
    })
    .await;
    let everything = list(TaskListFilter::default()).await;
    let paged: Vec<_> = first_page
        .tasks
        .iter()
        .chain(&second_page.tasks)
        .map(|item| item.task.id)
        .collect();
    let all: Vec<_> = everything.tasks.iter().map(|item| item.task.id).collect();
    assert_eq!(paged, all);
    assert!(second_page.next.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_missing_task_cannot_be_read(pool: PgPool) {
    let store = Store::new(pool);

    let error = store
        .get_task(TaskId(Uuid::new_v4()), None)
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskNotFound));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_task_reports_its_lease_and_repository_connection(pool: PgPool) {
    let store = Store::new(pool.clone());
    ensure_project_owner(&pool).await;
    let task_id = seed_task(&store).await;
    let agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, agent).await,
            claim(),
            "claim-1",
        )
        .await
        .unwrap();

    let detail = store.get_task(task_id, None).await.unwrap();

    let lease = detail.lease.unwrap();
    assert_eq!(lease.holder_id.0, agent);
    assert_eq!(lease.epoch, 1);
    assert_eq!(detail.task.status, "claimed");
    assert!(detail.repository.connection_id.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_connection_switches_serialize_on_the_repository(pool: PgPool) {
    ensure_project_owner(&pool).await;
    let store = Store::new(pool.clone());
    let (project_id, repository_id) = seed_repository(&store, "switch").await;
    let first = seed_connection(&pool, project_id, "first").await;
    let second = seed_connection(&pool, project_id, "second").await;
    let switch = |connection_id, key: &'static str| {
        let store = store.clone();
        async move {
            store
                .set_repository_connection(
                    repository_id,
                    SetRepositoryConnectionRequest {
                        connection_id: Some(connection_id),
                    },
                    None,
                    key,
                )
                .await
                .unwrap()
        }
    };

    let (a, b) = tokio::join!(switch(first, "to-first"), switch(second, "to-second"));

    // Each switch saw the state the other left behind, so the events chain.
    let previous: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT payload->>'previous_connection_id' FROM events
         WHERE event_type = 'io.magentos.repository.connection_changed.v1'
         ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(previous.len(), 2);
    assert!(previous[0].is_none());
    let winner = store.get_repository(repository_id).await.unwrap();
    let last = if winner.connection_id == a.connection_id {
        b
    } else {
        a
    };
    assert_eq!(previous[1], last.connection_id.map(|id| id.0.to_string()));
}
