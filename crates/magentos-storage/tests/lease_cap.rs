//! Integration tests for the per-project lease cap.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, CreateAgentRequest, CreateProjectRequest,
    CreateRepositoryRequest, CreateTaskRequest, OrganizationId, ProjectId, ProjectOwner,
    RenewTaskRequest, TaskId, UpdateProjectRequest,
};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

async fn store(pool: &PgPool) -> Store {
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'org') ON CONFLICT DO NOTHING")
        .bind(Uuid::nil())
        .execute(pool)
        .await
        .unwrap();
    Store::new(pool.clone())
}

async fn project(store: &Store, name: &str) -> ProjectId {
    store
        .create_project(
            CreateProjectRequest {
                name: name.to_owned(),
                owner: ProjectOwner::Organization(OrganizationId(Uuid::nil())),
            },
            &format!("project-{name}"),
        )
        .await
        .unwrap()
        .id
}

async fn task(store: &Store, project_id: ProjectId, key: &str) -> TaskId {
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id,
                name: format!("repo-{key}"),
                git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            &format!("repository-{key}"),
        )
        .await
        .unwrap();
    store
        .create_task(
            CreateTaskRequest {
                repository_id: repository.id,
                title: "task".to_owned(),
                base_sha: "a".repeat(40),
                description: None,
                priority: None,
                external_link: None,
            },
            &format!("task-{key}"),
        )
        .await
        .unwrap()
        .id
}

async fn agent(store: &Store, project_id: ProjectId, name: &str) -> AgentPrincipal {
    let agent = store
        .create_agent(
            project_id,
            CreateAgentRequest {
                name: name.to_owned(),
                ..CreateAgentRequest::default()
            },
            None,
            &format!("agent-{name}"),
        )
        .await
        .unwrap();
    AgentPrincipal {
        agent_id: agent.id,
        project_id,
    }
}

async fn set_cap(store: &Store, project_id: ProjectId, seconds: u32, key: &str) {
    store
        .update_project(
            project_id,
            UpdateProjectRequest {
                name: None,
                max_lease_seconds: Some(seconds),
            },
            None,
            key,
        )
        .await
        .unwrap();
}

fn claim(seconds: Option<u32>) -> ClaimTaskRequest {
    ClaimTaskRequest {
        requested_lease_seconds: seconds,
    }
}

fn renew(epoch: i64, seconds: Option<u32>) -> RenewTaskRequest {
    RenewTaskRequest {
        lease_epoch: epoch,
        requested_lease_seconds: seconds,
    }
}

/// The lease length in seconds as the database granted it.
async fn lease_seconds(pool: &PgPool, task_id: TaskId) -> i64 {
    sqlx::query_scalar(
        "SELECT round(extract(epoch FROM expires_at - now()))::bigint + 0 FROM leases
         WHERE resource_id = $1",
    )
    .bind(task_id.0)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_project_that_never_set_a_cap_keeps_the_old_default(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let holder = agent(&store, project_id, "a").await;
    let task_id = task(&store, project_id, "1").await;

    assert_eq!(
        store
            .get_project(project_id)
            .await
            .unwrap()
            .max_lease_seconds,
        300
    );
    let granted = store
        .claim_task(task_id, holder, claim(Some(5000)), "claim")
        .await
        .unwrap();

    assert_eq!(granted.max_lease_seconds, 300);
    let seconds = (granted.expires_at - granted.renew_before.unwrap()).num_seconds();
    assert_eq!(seconds, 100, "renewal is due one third before expiry");
    assert!((299..=300).contains(&lease_seconds(&pool, task_id).await));
}

#[sqlx::test(migrations = "../../migrations")]
async fn claim_and_renew_follow_the_project_cap(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let holder = agent(&store, project_id, "a").await;
    let task_id = task(&store, project_id, "1").await;
    set_cap(&store, project_id, 900, "cap").await;

    // Asking for nothing means the cap; asking for more is clamped to it.
    let granted = store
        .claim_task(task_id, holder, claim(None), "claim")
        .await
        .unwrap();
    assert_eq!(granted.max_lease_seconds, 900);
    assert!((899..=900).contains(&lease_seconds(&pool, task_id).await));
    assert_eq!(
        (granted.expires_at - granted.renew_before.unwrap()).num_seconds(),
        300
    );

    store
        .renew_task(task_id, holder, renew(1, Some(60)), "renew-short")
        .await
        .unwrap();
    assert!((59..=60).contains(&lease_seconds(&pool, task_id).await));

    let renewed = store
        .renew_task(task_id, holder, renew(1, Some(100_000)), "renew-long")
        .await
        .unwrap();
    assert_eq!(renewed.lease_epoch, 1, "a renewal keeps the epoch");
    assert_eq!(renewed.max_lease_seconds, 900);
    assert!((899..=900).contains(&lease_seconds(&pool, task_id).await));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_cap_applies_to_the_next_call_and_leaves_granted_leases_alone(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let holder = agent(&store, project_id, "a").await;
    let task_id = task(&store, project_id, "1").await;
    set_cap(&store, project_id, 1800, "cap-high").await;
    store
        .claim_task(task_id, holder, claim(None), "claim")
        .await
        .unwrap();
    assert!((1799..=1800).contains(&lease_seconds(&pool, task_id).await));

    set_cap(&store, project_id, 60, "cap-low").await;
    assert!(
        (1799..=1800).contains(&lease_seconds(&pool, task_id).await),
        "lowering the cap does not shorten a lease already granted"
    );
    let renewed = store
        .renew_task(task_id, holder, renew(1, None), "renew")
        .await
        .unwrap();
    assert_eq!(renewed.max_lease_seconds, 60);
    assert!((59..=60).contains(&lease_seconds(&pool, task_id).await));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_cap_belongs_to_one_project(pool: PgPool) {
    let store = store(&pool).await;
    let slow = project(&store, "slow").await;
    let other = project(&store, "other").await;
    set_cap(&store, slow, 1800, "cap").await;
    let holder = agent(&store, other, "a").await;
    let task_id = task(&store, other, "1").await;

    let granted = store
        .claim_task(task_id, holder, claim(None), "claim")
        .await
        .unwrap();

    assert_eq!(granted.max_lease_seconds, 300);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_update_is_validated_replayed_and_recorded(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;

    for invalid in [0, 59, 1801] {
        let error = store
            .update_project(
                project_id,
                UpdateProjectRequest {
                    name: None,
                    max_lease_seconds: Some(invalid),
                },
                None,
                &format!("invalid-{invalid}"),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, StorageError::InvalidRequest(_)),
            "{invalid}"
        );
    }

    let update = || UpdateProjectRequest {
        name: None,
        max_lease_seconds: Some(600),
    };
    let first = store
        .update_project(project_id, update(), None, "update")
        .await
        .unwrap();
    let replay = store
        .update_project(project_id, update(), None, "update")
        .await
        .unwrap();
    assert_eq!(first.max_lease_seconds, 600);
    assert_eq!(replay.max_lease_seconds, 600);
    let error = store
        .update_project(
            project_id,
            UpdateProjectRequest {
                name: None,
                max_lease_seconds: Some(700),
            },
            None,
            "update",
        )
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::IdempotencyKeyReused));
    let error = store
        .update_project(ProjectId(Uuid::new_v4()), update(), None, "elsewhere")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::ProjectNotFound));

    let changes: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT before_state->>'max_lease_seconds', after_state->>'max_lease_seconds'
         FROM change_log WHERE table_name = 'projects' AND change_kind = 'update'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        changes,
        vec![(Some("300".to_owned()), Some("600".to_owned()))],
        "the replay wrote no second row"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_schema_refuses_a_cap_outside_the_range(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;

    for invalid in [0, 59, 1801] {
        let result = sqlx::query("UPDATE projects SET max_lease_seconds = $2 WHERE id = $1")
            .bind(project_id.0)
            .bind(invalid)
            .execute(&pool)
            .await;
        assert!(result.is_err(), "{invalid}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_lease_shows_when_it_was_last_renewed_and_the_task_its_attempts(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let holder = agent(&store, project_id, "a").await;
    let task_id = task(&store, project_id, "1").await;

    let fresh = store.get_task(task_id, None).await.unwrap();
    assert_eq!((fresh.task.attempts, fresh.task.max_attempts), (0, 3));

    let claimed = store
        .claim_task(task_id, holder, claim(Some(120)), "claim")
        .await
        .unwrap();
    let detail = store.get_task(task_id, None).await.unwrap();
    let lease = detail.lease.unwrap();
    assert_eq!(detail.task.attempts, 1, "a claim uses an attempt");
    let renewed_at = lease.renewed_at.expect("a claim records its time");
    assert_eq!((lease.expires_at - renewed_at).num_seconds(), 120);
    assert_eq!(lease.renew_before(), claimed.renew_before);

    let renewed = store
        .renew_task(task_id, holder, renew(1, Some(90)), "renew")
        .await
        .unwrap();
    let listed = store
        .list_tasks(Some(project_id), &Default::default())
        .await
        .unwrap();
    let item = listed
        .tasks
        .iter()
        .find(|item| item.task.id == task_id)
        .unwrap();
    let lease = item.lease.as_ref().unwrap();
    assert!(lease.renewed_at.unwrap() >= renewed_at);
    assert_eq!(lease.renew_before(), renewed.renew_before);
    assert_eq!(item.task.attempts, 1, "a renewal uses none");
}
