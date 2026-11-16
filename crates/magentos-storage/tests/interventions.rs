//! The operator stepping in, against a real PostgreSQL: requeuing a stopped
//! task, the interventions report, and dead letters.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, OrganizationId, Principal,
    ProjectOwner, RequeueTaskRequest, TaskId,
};
use magentos_storage::{ChangeContext, StorageError, Store, with_change_context};
use sqlx::PgPool;
use uuid::Uuid;

const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

async fn setup(pool: &PgPool) -> (Store, TaskId) {
    let store = Store::new(pool.clone());
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
        .bind(Uuid::nil())
        .bind("test-organization")
        .execute(pool)
        .await
        .unwrap();
    let project = store
        .create_project(
            CreateProjectRequest {
                name: "seed".to_owned(),
                owner: ProjectOwner::Organization(OrganizationId(Uuid::nil())),
            },
            "seed-project",
        )
        .await
        .unwrap();
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id: project.id,
                name: "repo".to_owned(),
                git_remote_url: "https://github.com/acme/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            "seed-repository",
        )
        .await
        .unwrap();
    let task = store
        .create_task(
            CreateTaskRequest {
                repository_id: repository.id,
                title: "seed task".to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
            },
            "seed-task",
        )
        .await
        .unwrap();
    (store, task.id)
}

async fn set_task(pool: &PgPool, task: TaskId, status: &str, attempts: i32) {
    sqlx::query("UPDATE tasks SET status = $2, attempts = $3, max_attempts = $3 WHERE id = $1")
        .bind(task.0)
        .bind(status)
        .bind(attempts)
        .execute(pool)
        .await
        .unwrap();
}

fn operator() -> ChangeContext {
    ChangeContext {
        principal: Some(Principal::Operator { label: None }),
        request_id: None,
    }
}

fn requeue(extra_attempts: u32) -> RequeueTaskRequest {
    RequeueTaskRequest { extra_attempts }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_task_goes_back_to_the_queue_with_more_attempts(pool: PgPool) {
    let (store, task) = setup(&pool).await;
    set_task(&pool, task, "failed", 3).await;

    let requeued = store
        .requeue_task(task, requeue(2), None, "requeue-1")
        .await
        .unwrap();
    let replayed = store
        .requeue_task(task, requeue(2), None, "requeue-1")
        .await
        .unwrap();

    assert_eq!(requeued.status, "ready");
    assert_eq!((requeued.attempts, requeued.max_attempts), (3, 5));
    assert_eq!(
        (replayed.version, replayed.max_attempts),
        (requeued.version, requeued.max_attempts),
        "a repeated key replays the answer"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_a_stopped_task_can_be_requeued(pool: PgPool) {
    let (store, task) = setup(&pool).await;

    let ready = store
        .requeue_task(task, requeue(1), None, "requeue-1")
        .await;

    assert!(matches!(ready, Err(StorageError::TaskNotRequeueable)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_report_counts_operator_interventions_against_merged_changes(pool: PgPool) {
    let (store, task) = setup(&pool).await;
    set_task(&pool, task, "blocked", 1).await;
    with_change_context(operator(), async {
        store
            .requeue_task(task, requeue(1), None, "requeue-1")
            .await
            .unwrap();
    })
    .await;
    // The same operation by anyone else is not an intervention.
    set_task(&pool, task, "failed", 1).await;
    store
        .requeue_task(task, requeue(1), None, "requeue-2")
        .await
        .unwrap();
    let change = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO changes
            (id, task_id, proposed_by, lease_epoch, base_sha, result_sha, branch, status)
         VALUES ($1, $2, $3, 1, $4, $5, 'branch', 'integrated')",
    )
    .bind(change)
    .bind(task.0)
    .bind(Uuid::new_v4())
    .bind(BASE_SHA)
    .bind("b".repeat(40))
    .execute(&pool)
    .await
    .unwrap();
    for (change_id, merged) in [(change, true)] {
        sqlx::query(
            "INSERT INTO change_integrations
                (change_id, task_id, pull_request_number, pull_request_url, target_branch,
                 merged_at)
             VALUES ($1, $2, 1, 'https://github.com/acme/repo/pull/1', 'main',
                     CASE WHEN $3 THEN now() END)",
        )
        .bind(change_id)
        .bind(task.0)
        .bind(merged)
        .execute(&pool)
        .await
        .unwrap();
    }

    let report = store.intervention_report(7).await.unwrap();

    assert_eq!(report.days.len(), 7);
    assert_eq!(report.interventions, 1);
    assert_eq!(report.integrated, 1);
    assert_eq!(report.per_integrated, Some(1.0));
    assert_eq!(report.operations[0].operation, "tasks.requeue");
    let today = report.days.last().unwrap();
    assert_eq!((today.interventions, today.integrated), (1, 1));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_dead_letter_is_listed_until_it_is_sent_back(pool: PgPool) {
    let store = Store::new(pool.clone());
    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events (aggregate_type, aggregate_id, sequence, event_type, payload)
         VALUES ('change', $1, 1, 'io.magentos.change.proposed.v1', '{}') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .fetch_one(&pool)
    .await
    .unwrap();
    let delivery = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO outbox (id, event_id, destination, attempts, last_error, dead_lettered_at)
         VALUES ($1, $2, 'io.magentos.integration', 8, 'host unreachable', now())",
    )
    .bind(delivery)
    .bind(event_id)
    .execute(&pool)
    .await
    .unwrap();

    let listed = store.dead_letters().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].attempts, 8);
    assert_eq!(listed[0].last_error.as_deref(), Some("host unreachable"));

    let retried = store
        .retry_dead_letter(delivery, None, "retry-1")
        .await
        .unwrap();
    assert_eq!(retried.attempts, 0);
    assert!(store.dead_letters().await.unwrap().is_empty());
    let due: bool = sqlx::query_scalar(
        "SELECT dead_lettered_at IS NULL AND next_attempt_at <= now() FROM outbox WHERE id = $1",
    )
    .bind(delivery)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(due, "the worker claims it again");
    assert!(matches!(
        store.retry_dead_letter(delivery, None, "retry-2").await,
        Err(StorageError::DeliveryNotFound)
    ));
}
