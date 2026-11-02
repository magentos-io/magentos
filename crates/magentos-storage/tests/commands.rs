//! Integration tests for transactional commands against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentId, ClaimTaskRequest, CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest,
    OrganizationId, ProjectOwner, TaskId,
};
use magentos_storage::{StorageError, Store};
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

fn claim(agent_id: Uuid) -> ClaimTaskRequest {
    ClaimTaskRequest {
        agent_id: AgentId(agent_id),
        requested_lease_seconds: 60,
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
        .claim_task(task_id, claim(agent), "claim-1")
        .await
        .unwrap();
    let second = store
        .claim_task(task_id, claim(agent), "claim-1")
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
        .claim_task(task_id, claim(Uuid::new_v4()), "claim-1")
        .await
        .unwrap();
    let keys_before = count(&pool, "SELECT count(*) FROM idempotency_keys").await;

    let error = store
        .claim_task(task_id, claim(Uuid::new_v4()), "claim-2")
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
        .claim_task(task_id, claim(Uuid::new_v4()), "claim-1")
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
            (1, "magentos.task.created.v1".to_owned()),
            (2, "magentos.task.claimed.v1".to_owned()),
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
