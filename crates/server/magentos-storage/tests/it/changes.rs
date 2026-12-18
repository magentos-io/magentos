//! Integration tests for proposed changes against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::BASE_SHA;
use magentos_contracts::{
    AgentId, AgentPrincipal, ChangeId, ClaimTaskRequest, CreateTaskRequest, ProjectId,
    ProposeChangeRequest, TaskId, ValidationError,
};
use magentos_domain::{ChangeStatus, TaskStatus};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

fn sha(index: u32) -> String {
    format!("{index:040x}")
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

/// The agent `agent_id`, authenticated for a project that holds no task here.
fn elsewhere(agent_id: Uuid) -> AgentPrincipal {
    AgentPrincipal {
        agent_id: AgentId(agent_id),
        project_id: ProjectId(Uuid::new_v4()),
    }
}

fn proposal(lease_epoch: i64, result_sha: &str) -> ProposeChangeRequest {
    ProposeChangeRequest {
        lease_epoch,
        result_sha: result_sha.to_owned(),
        branch: "magentos/task".to_owned(),
    }
}

/// A store with one ready task whose baseline is [`BASE_SHA`].
async fn setup(pool: &PgPool) -> (Store, TaskId) {
    let (store, seeded) = common::seed(pool).await;
    (store, seeded.task)
}

/// A store with a task already claimed by the returned agent at epoch 1.
async fn claimed(pool: &PgPool) -> (Store, TaskId, Uuid) {
    let (store, task_id) = setup(pool).await;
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
    (store, task_id, agent)
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn task_status(pool: &PgPool, task_id: TaskId) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(task_id.0)
        .fetch_one(pool)
        .await
        .unwrap()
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

async fn insert_change(pool: &PgPool, task_id: TaskId, result_sha: &str, status: &str) {
    sqlx::query(
        "INSERT INTO changes
            (id, task_id, proposed_by, lease_epoch, base_sha, result_sha, branch, status)
         VALUES ($1, $2, $3, 1, $4, $5, 'branch', $6)",
    )
    .bind(Uuid::new_v4())
    .bind(task_id.0)
    .bind(Uuid::new_v4())
    .bind(BASE_SHA)
    .bind(result_sha)
    .bind(status)
    .execute(pool)
    .await
    .map(|_| ())
    .unwrap_or_else(|error| panic!("inserting a {status} change failed: {error}"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn proposing_records_the_change_and_moves_the_task(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let version_before: i64 = sqlx::query_scalar("SELECT version FROM tasks WHERE id = $1")
        .bind(task_id.0)
        .fetch_one(&pool)
        .await
        .unwrap();

    let change = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    assert_eq!(change.task_id, task_id);
    assert_eq!(change.proposed_by, AgentId(agent));
    assert_eq!(change.lease_epoch, 1);
    assert_eq!(change.base_sha, BASE_SHA, "the base comes from the task");
    assert_eq!(change.result_sha, sha(1));
    assert_eq!(change.branch, "magentos/task");
    assert_eq!(change.status, ChangeStatus::Proposed.as_str());
    assert_eq!(change.version, 1);
    assert_eq!(
        task_status(&pool, task_id).await,
        TaskStatus::ChangeProposed.as_str()
    );
    let version_after: i64 = sqlx::query_scalar("SELECT version FROM tasks WHERE id = $1")
        .bind(task_id.0)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(version_after, version_before + 1);

    let stored = store.get_proposed_change(change.id, None).await.unwrap();
    assert_eq!(stored.id, change.id);
    assert_eq!(stored.result_sha, change.result_sha);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_result_is_stored_in_lower_case(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    let change = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &"ABCDEF0123".repeat(4)),
            "propose-1",
        )
        .await
        .unwrap();

    assert_eq!(change.result_sha, "abcdef0123".repeat(4));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_proposal_appends_change_and_task_events_to_the_outbox(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    let change = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    let change_events: Vec<Uuid> = sqlx::query_scalar(
        "SELECT aggregate_id FROM events WHERE event_type = 'io.magentos.change.proposed.v1'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(change_events, vec![change.id.0]);
    let task_events: Vec<Uuid> = sqlx::query_scalar(
        "SELECT aggregate_id FROM events WHERE event_type = 'io.magentos.task.change_proposed.v1'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(task_events, vec![task_id.0]);
    // Both events reach the event bus; the change also reaches the worker
    // that integrates it.
    let mut queued: Vec<(String, String)> = sqlx::query_as(
        "SELECT e.event_type, o.destination FROM outbox o JOIN events e ON e.id = o.event_id
         WHERE e.event_type IN
             ('io.magentos.change.proposed.v1', 'io.magentos.task.change_proposed.v1')
           AND o.published_at IS NULL",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    queued.sort();
    assert_eq!(
        queued,
        [
            ("io.magentos.change.proposed.v1", "io.magentos.event_bus"),
            ("io.magentos.change.proposed.v1", "io.magentos.integration"),
            (
                "io.magentos.task.change_proposed.v1",
                "io.magentos.event_bus"
            ),
        ]
        .map(|(event_type, destination)| (event_type.to_owned(), destination.to_owned()))
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_change_log_attributes_the_change_to_the_operation(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    let operations: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT DISTINCT operation FROM change_log WHERE table_name = 'changes'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(operations, vec![Some("changes.propose".to_owned())]);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn repeating_a_key_replays_the_first_change(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let request = || proposal(1, &sha(1));

    let first = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            request(),
            "propose-1",
        )
        .await
        .unwrap();
    let second = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            request(),
            "propose-1",
        )
        .await
        .unwrap();

    assert_eq!(first.id, second.id);
    assert_eq!(first.created_at, second.created_at);
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM events WHERE event_type = 'io.magentos.change.proposed.v1'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn reusing_a_key_with_another_result_is_rejected(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(2)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::IdempotencyKeyReused));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn concurrent_calls_with_one_key_create_one_change(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    let calls: Vec<_> = (0..8)
        .map(|_| {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .propose_change(
                        task_id,
                        principal(&store, task_id, agent).await,
                        proposal(1, &sha(1)),
                        "race",
                    )
                    .await
            })
        })
        .collect();

    let mut ids = Vec::new();
    for call in calls {
        ids.push(call.await.unwrap().unwrap().id);
    }

    ids.dedup();
    assert_eq!(ids.len(), 1, "every call sees the same change");
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn competing_proposals_have_exactly_one_winner(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    let calls: Vec<_> = (1..=8)
        .map(|index| {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .propose_change(
                        task_id,
                        principal(&store, task_id, agent).await,
                        proposal(1, &sha(index)),
                        &format!("propose-{index}"),
                    )
                    .await
            })
        })
        .collect();

    let mut winners = 0;
    for call in calls {
        match call.await.unwrap() {
            Ok(_) => winners += 1,
            Err(error) => assert!(
                matches!(error, StorageError::TaskNotProposable),
                "{error:?}"
            ),
        }
    }

    assert_eq!(winners, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_second_proposal_with_a_new_key_is_refused(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-2",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskNotProposable));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_superseded_epoch_cannot_propose(pool: PgPool) {
    let (store, task_id, first_agent) = claimed(&pool).await;
    expire_lease(&pool, task_id).await;
    let second_agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, second_agent).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap();

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, first_agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::StaleLeaseEpoch));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
    assert_eq!(
        task_status(&pool, task_id).await,
        TaskStatus::Claimed.as_str()
    );

    // The new holder, at the new epoch, is not affected by the stale attempt.
    store
        .propose_change(
            task_id,
            principal(&store, task_id, second_agent).await,
            proposal(2, &sha(1)),
            "propose-2",
        )
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_the_holder_can_propose(pool: PgPool) {
    let (store, task_id, _holder) = claimed(&pool).await;

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::LeaseNotHeld));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_that_was_never_claimed_cannot_receive_a_change(pool: PgPool) {
    let (store, task_id) = setup(&pool).await;

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::LeaseNotHeld));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_expired_lease_cannot_propose(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    expire_lease(&pool, task_id).await;

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::LeaseExpired));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_released_task_cannot_receive_a_change(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .release_task(
            task_id,
            principal(&store, task_id, agent).await,
            magentos_contracts::ReleaseTaskRequest { lease_epoch: 1 },
            "release-1",
        )
        .await
        .unwrap();

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskNotProposable));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_unknown_task_is_not_found(pool: PgPool) {
    let store = Store::new(pool.clone());

    let error = store
        .propose_change(
            TaskId(Uuid::new_v4()),
            elsewhere(Uuid::new_v4()),
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskNotFound));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_result_equal_to_the_base_is_refused(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    for result in [BASE_SHA.to_owned(), BASE_SHA.to_ascii_uppercase()] {
        let error = store
            .propose_change(
                task_id,
                principal(&store, task_id, agent).await,
                proposal(1, &result),
                "propose-1",
            )
            .await
            .unwrap_err();

        assert!(
            matches!(
                error,
                StorageError::InvalidChange(ValidationError::ChangeDoesNotAdvanceBase)
            ),
            "{error:?}"
        );
    }
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
    assert_eq!(
        task_status(&pool, task_id).await,
        TaskStatus::Claimed.as_str()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_result_must_use_the_hash_algorithm_of_the_base(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &"b".repeat(64)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        StorageError::InvalidChange(ValidationError::MismatchedGitObjectFormat)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn malformed_proposals_are_refused_before_touching_the_task(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let cases = [
        (proposal(0, &sha(1)), ValidationError::InvalidLeaseEpoch),
        (proposal(1, "not-a-sha"), ValidationError::InvalidResultSha),
        (
            ProposeChangeRequest {
                branch: "--upload-pack=evil".to_owned(),
                ..proposal(1, &sha(1))
            },
            ValidationError::InvalidBranchName,
        ),
    ];

    for (request, expected) in cases {
        let error = store
            .propose_change(
                task_id,
                principal(&store, task_id, agent).await,
                request,
                "propose-1",
            )
            .await
            .unwrap_err();

        match error {
            StorageError::InvalidChange(actual) => assert_eq!(actual, expected),
            other => panic!("expected {expected:?}, got {other:?}"),
        }
    }
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_result_can_be_proposed_only_once_per_task(pool: PgPool) {
    let (store, task_id, first_agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, first_agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();
    // The change went stale and the task was handed back for another attempt.
    sqlx::query("UPDATE changes SET status = 'stale', version = version + 1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tasks SET status = 'ready' WHERE id = $1")
        .bind(task_id.0)
        .execute(&pool)
        .await
        .unwrap();
    expire_lease(&pool, task_id).await;
    let second_agent = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, second_agent).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap();

    let repeated = store
        .propose_change(
            task_id,
            principal(&store, task_id, second_agent).await,
            proposal(2, &sha(1)),
            "propose-2",
        )
        .await
        .unwrap_err();
    let fresh = store
        .propose_change(
            task_id,
            principal(&store, task_id, second_agent).await,
            proposal(2, &sha(2)),
            "propose-3",
        )
        .await
        .unwrap();

    assert!(matches!(repeated, StorageError::ChangeAlreadyProposed));
    assert_eq!(fresh.lease_epoch, 2);
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 2);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_database_refuses_a_second_open_change(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();
    // Simulate drift: the task claims to accept a change while one is open.
    sqlx::query("UPDATE tasks SET status = 'claimed' WHERE id = $1")
        .bind(task_id.0)
        .execute(&pool)
        .await
        .unwrap();

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(2)),
            "propose-2",
        )
        .await
        .unwrap_err();

    assert!(
        matches!(error, StorageError::TaskHasOpenChange),
        "{error:?}"
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_unknown_change_is_not_found(pool: PgPool) {
    let store = Store::new(pool);

    let error = store
        .get_proposed_change(ChangeId(Uuid::new_v4()), None)
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::ChangeNotFound));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_tasks_changes_are_listed_oldest_first(pool: PgPool) {
    let (store, task_id) = setup(&pool).await;
    // A second task in the same repository, whose changes must not show up.
    let repository_id = store
        .get_task(task_id, None)
        .await
        .unwrap()
        .task
        .repository_id;
    let other_task = store
        .create_task(
            CreateTaskRequest {
                parent_task_id: None,
                kind: None,
                assigned_agent_id: None,
                repository_id,
                title: "other".to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            "other-task",
        )
        .await
        .unwrap()
        .id;
    insert_change(&pool, task_id, &sha(1), "stale").await;
    insert_change(&pool, other_task, &sha(9), "proposed").await;
    insert_change(&pool, task_id, &sha(2), "proposed").await;

    let changes = store.list_proposed_changes(task_id, None).await.unwrap();

    let listed: Vec<_> = changes
        .iter()
        .map(|change| (change.result_sha.as_str(), change.status.as_str()))
        .collect();
    assert_eq!(
        listed,
        [(sha(1).as_str(), "stale"), (sha(2).as_str(), "proposed")]
    );
    assert!(changes.iter().all(|change| change.task_id == task_id));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_without_changes_lists_none(pool: PgPool) {
    let (store, task_id) = setup(&pool).await;
    let project = store.get_task(task_id, None).await.unwrap().project_id;

    let changes = store
        .list_proposed_changes(task_id, Some(project))
        .await
        .unwrap();

    assert!(changes.is_empty());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn listing_another_projects_task_or_an_unknown_one_is_not_found(pool: PgPool) {
    let (store, task_id) = setup(&pool).await;
    insert_change(&pool, task_id, &sha(1), "proposed").await;

    for (task, scope) in [
        (task_id, Some(ProjectId(Uuid::new_v4()))),
        (TaskId(Uuid::new_v4()), None),
    ] {
        let error = store.list_proposed_changes(task, scope).await.unwrap_err();
        assert!(matches!(error, StorageError::TaskNotFound), "{error:?}");
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_the_lifecycle_columns_can_change(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let change = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    for assignment in [
        format!("result_sha = '{}'", sha(2)),
        format!("base_sha = '{}'", sha(3)),
        "branch = 'other'".to_owned(),
        "lease_epoch = 2".to_owned(),
        format!("proposed_by = '{}'", Uuid::new_v4()),
        "created_at = now() + interval '1 day'".to_owned(),
    ] {
        let error = sqlx::query(&format!("UPDATE changes SET {assignment}"))
            .execute(&pool)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("immutable"),
            "{assignment}: {error}"
        );
    }

    sqlx::query("UPDATE changes SET status = 'validating', version = version + 1")
        .execute(&pool)
        .await
        .unwrap();
    let stored = store.get_proposed_change(change.id, None).await.unwrap();
    assert_eq!(stored.status, "validating");
    assert_eq!(stored.version, 2);
    assert_eq!(stored.result_sha, sha(1));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_with_changes_needs_force_to_be_deleted(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();
    // With the lease gone, only the change can be what blocks the delete.
    sqlx::query("DELETE FROM leases WHERE resource_id = $1")
        .bind(task_id.0)
        .execute(&pool)
        .await
        .unwrap();

    let refused = store
        .delete_task(task_id, false, "delete-1")
        .await
        .unwrap_err();
    assert!(matches!(refused, StorageError::ResourceHasDependents));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);

    store.delete_task(task_id, true, "delete-2").await.unwrap();
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_a_repository_by_force_removes_its_tasks_changes(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();
    let repository = store.get_task(task_id, None).await.unwrap().repository.id;

    store
        .delete_repository(repository, true, "delete-1")
        .await
        .unwrap();

    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM tasks").await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_database_accepts_exactly_the_domain_change_statuses(pool: PgPool) {
    let (_store, task_id) = setup(&pool).await;
    insert_change(&pool, task_id, &sha(1), "proposed").await;

    for status in ChangeStatus::ALL {
        sqlx::query("UPDATE changes SET status = $1")
            .bind(status.as_str())
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{status} is refused by the database: {error}"));
    }
    let refused = sqlx::query("UPDATE changes SET status = 'merged'")
        .execute(&pool)
        .await;
    assert!(
        refused.is_err(),
        "the database accepts a status the domain lacks"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_open_change_index_matches_the_domain(pool: PgPool) {
    let (_store, task_id) = setup(&pool).await;

    for status in ChangeStatus::ALL {
        sqlx::query("DELETE FROM changes")
            .execute(&pool)
            .await
            .unwrap();
        insert_change(&pool, task_id, &sha(1), status.as_str()).await;

        let second = sqlx::query(
            "INSERT INTO changes
                (id, task_id, proposed_by, lease_epoch, base_sha, result_sha, branch)
             VALUES ($1, $2, $3, 1, $4, $5, 'branch')",
        )
        .bind(Uuid::new_v4())
        .bind(task_id.0)
        .bind(Uuid::new_v4())
        .bind(BASE_SHA)
        .bind(sha(2))
        .execute(&pool)
        .await;

        assert_eq!(
            second.is_err(),
            status.is_open(),
            "a second change next to a {status} one: the index and ChangeStatus::is_open disagree"
        );
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn preparing_a_proposal_returns_the_target_and_writes_nothing(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let events_before = count(&pool, "SELECT count(*) FROM events").await;
    let log_before = count(&pool, "SELECT count(*) FROM change_log").await;

    let target = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, agent).await,
            &proposal(1, &sha(1)),
        )
        .await
        .unwrap();

    assert_eq!(target.base_sha, BASE_SHA);
    assert_eq!(
        target.git_remote_url.as_str(),
        "https://example.com/repo.git"
    );
    assert_eq!(target.default_ref, "refs/heads/main");
    assert!(target.connection_id.is_none());
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 0);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM events").await,
        events_before
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM change_log").await,
        log_before
    );
    assert_eq!(
        task_status(&pool, task_id).await,
        TaskStatus::Claimed.as_str(),
        "preparing does not move the task"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn preparing_refuses_a_caller_who_could_not_propose(pool: PgPool) {
    let (store, task_id, holder) = claimed(&pool).await;

    let stranger = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            &proposal(1, &sha(1)),
        )
        .await
        .unwrap_err();
    let wrong_epoch = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, holder).await,
            &proposal(9, &sha(1)),
        )
        .await
        .unwrap_err();
    let unknown = store
        .prepare_change_proposal(
            TaskId(Uuid::new_v4()),
            elsewhere(holder),
            &proposal(1, &sha(1)),
        )
        .await
        .unwrap_err();
    expire_lease(&pool, task_id).await;
    let expired = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, holder).await,
            &proposal(1, &sha(1)),
        )
        .await
        .unwrap_err();

    assert!(matches!(stranger, StorageError::LeaseNotHeld));
    assert!(matches!(wrong_epoch, StorageError::StaleLeaseEpoch));
    assert!(matches!(unknown, StorageError::TaskNotFound));
    assert!(matches!(expired, StorageError::LeaseExpired));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn preparing_refuses_a_task_that_never_had_a_lease(pool: PgPool) {
    let (store, task_id) = setup(&pool).await;

    let error = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, Uuid::new_v4()).await,
            &proposal(1, &sha(1)),
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::LeaseNotHeld));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn preparing_refuses_a_task_that_already_has_a_change(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    let error = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, agent).await,
            &proposal(1, &sha(2)),
        )
        .await
        .unwrap_err();

    assert!(matches!(error, StorageError::TaskNotProposable));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn preparing_refuses_malformed_input_and_a_result_equal_to_the_base(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;

    let malformed = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, agent).await,
            &proposal(0, &sha(1)),
        )
        .await
        .unwrap_err();
    let unchanged = store
        .prepare_change_proposal(
            task_id,
            principal(&store, task_id, agent).await,
            &proposal(1, BASE_SHA),
        )
        .await
        .unwrap_err();

    assert!(matches!(
        malformed,
        StorageError::InvalidChange(ValidationError::InvalidLeaseEpoch)
    ));
    assert!(matches!(
        unchanged,
        StorageError::InvalidChange(ValidationError::ChangeDoesNotAdvanceBase)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_stored_proposal_is_replayed_without_proposing(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let request = proposal(1, &sha(1));
    assert!(
        store
            .replay_proposed_change(
                task_id,
                principal(&store, task_id, agent).await,
                &request,
                "propose-1"
            )
            .await
            .unwrap()
            .is_none(),
        "nothing is stored before the first call"
    );
    let first = store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();

    let replayed = store
        .replay_proposed_change(
            task_id,
            principal(&store, task_id, agent).await,
            &request,
            "propose-1",
        )
        .await
        .unwrap()
        .expect("the stored outcome is found");
    let other_key = store
        .replay_proposed_change(
            task_id,
            principal(&store, task_id, agent).await,
            &request,
            "propose-2",
        )
        .await
        .unwrap();
    let other_request = store
        .replay_proposed_change(
            task_id,
            principal(&store, task_id, agent).await,
            &proposal(1, &sha(2)),
            "propose-1",
        )
        .await
        .unwrap_err();

    assert_eq!(replayed.id, first.id);
    assert_eq!(replayed.created_at, first.created_at);
    assert!(other_key.is_none(), "a new key is a new request");
    assert!(matches!(other_request, StorageError::IdempotencyKeyReused));
    assert_eq!(count(&pool, "SELECT count(*) FROM changes").await, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_expired_record_is_not_replayed(pool: PgPool) {
    let (store, task_id, agent) = claimed(&pool).await;
    let request = proposal(1, &sha(1));
    store
        .propose_change(
            task_id,
            principal(&store, task_id, agent).await,
            proposal(1, &sha(1)),
            "propose-1",
        )
        .await
        .unwrap();
    sqlx::query(
        "UPDATE idempotency_keys SET expires_at = now() - interval '1 second'
         WHERE scope = 'changes.propose'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let replayed = store
        .replay_proposed_change(
            task_id,
            principal(&store, task_id, agent).await,
            &request,
            "propose-1",
        )
        .await
        .unwrap();

    assert!(replayed.is_none());
}

async fn repository_of(store: &Store, task_id: TaskId) -> magentos_contracts::RepositoryId {
    store
        .get_task(task_id, None)
        .await
        .unwrap()
        .task
        .repository_id
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_push_is_prepared_for_the_holder_of_the_lease(pool: PgPool) {
    let (store, task_id, holder) = claimed(&pool).await;
    let log_before = count(&pool, "SELECT count(*) FROM change_log").await;

    let target = store
        .prepare_push(
            repository_of(&store, task_id).await,
            task_id,
            principal(&store, task_id, holder).await,
            1,
        )
        .await
        .unwrap();

    assert_eq!(target.base_sha, BASE_SHA);
    assert_eq!(
        target.git_remote_url.as_str(),
        "https://example.com/repo.git"
    );
    assert!(target.connection_id.is_none());
    assert_eq!(
        count(&pool, "SELECT count(*) FROM change_log").await,
        log_before,
        "preparing a push writes nothing"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_push_is_refused_without_the_lease(pool: PgPool) {
    let (store, task_id, holder) = claimed(&pool).await;
    let repository_id = repository_of(&store, task_id).await;
    let push = async |repository_id, task_id, agent, epoch| {
        store
            .prepare_push(repository_id, task_id, agent, epoch)
            .await
            .unwrap_err()
    };

    let stranger = push(
        repository_id,
        task_id,
        principal(&store, task_id, Uuid::new_v4()).await,
        1,
    )
    .await;
    let other_epoch = push(
        repository_id,
        task_id,
        principal(&store, task_id, holder).await,
        2,
    )
    .await;
    let other_repository = push(
        magentos_contracts::RepositoryId(Uuid::new_v4()),
        task_id,
        principal(&store, task_id, holder).await,
        1,
    )
    .await;
    let other_project = push(repository_id, task_id, elsewhere(holder), 1).await;
    expire_lease(&pool, task_id).await;
    let expired = push(
        repository_id,
        task_id,
        principal(&store, task_id, holder).await,
        1,
    )
    .await;

    assert!(matches!(stranger, StorageError::LeaseNotHeld));
    assert!(matches!(other_epoch, StorageError::StaleLeaseEpoch));
    assert!(matches!(other_repository, StorageError::TaskNotFound));
    assert!(matches!(other_project, StorageError::TaskNotFound));
    assert!(matches!(expired, StorageError::LeaseExpired));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_push_is_refused_once_the_lease_is_taken_over(pool: PgPool) {
    let (store, task_id, holder) = claimed(&pool).await;
    expire_lease(&pool, task_id).await;
    let successor = Uuid::new_v4();
    store
        .claim_task(
            task_id,
            principal(&store, task_id, successor).await,
            claim(),
            "claim-2",
        )
        .await
        .unwrap();
    let repository_id = repository_of(&store, task_id).await;

    let former = store
        .prepare_push(
            repository_id,
            task_id,
            principal(&store, task_id, holder).await,
            1,
        )
        .await
        .unwrap_err();
    let current = store
        .prepare_push(
            repository_id,
            task_id,
            principal(&store, task_id, successor).await,
            2,
        )
        .await;

    assert!(matches!(former, StorageError::StaleLeaseEpoch));
    assert!(current.is_ok());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_change_cannot_name_the_branch_of_another_lease(pool: PgPool) {
    let (store, task_id, holder) = claimed(&pool).await;
    let request = ProposeChangeRequest {
        branch: magentos_contracts::task_branch(task_id, 2),
        ..proposal(1, &sha(1))
    };

    let error = store
        .propose_change(
            task_id,
            principal(&store, task_id, holder).await,
            request,
            "propose-foreign",
        )
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        StorageError::InvalidChange(ValidationError::ForeignTaskBranch(_))
    ));
}
