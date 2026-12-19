//! Integration tests for scoped secrets: which secrets a task receives, under
//! which lease, and how they are recorded.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{agent, project, store, task, user};
use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, CreateProjectRequest, EnvironmentName, OrganizationId,
    ProjectId, ProjectOwner, RepositoryId, SecretExposure, SecretName, SecretScope, TaskId,
};
use magentos_storage::{SecretKey, StorageError, Store, TaskSecretRef};
use sqlx::PgPool;
use uuid::Uuid;

const ORGANIZATION: SecretScope = SecretScope::Organization(OrganizationId(Uuid::nil()));

fn name(value: &str) -> SecretName {
    SecretName::new(value).unwrap()
}

async fn set(store: &Store, scope: SecretScope, secret: &str, exposure: SecretExposure) {
    store
        .set_secret(
            SecretKey {
                scope,
                environment: None,
                name: name(secret),
            },
            exposure,
            1,
            None,
            &format!("set-{scope:?}-{secret}"),
        )
        .await
        .unwrap();
}

/// A task of `project_id` claimed by a new agent of the project.
async fn claimed(store: &Store, project_id: ProjectId, key: &str) -> (TaskId, AgentPrincipal, i64) {
    let holder = agent(store, project_id, key).await;
    let task_id = task(store, project_id, key).await;
    let claim = store
        .claim_task(
            task_id,
            holder,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            &format!("claim-{key}"),
        )
        .await
        .unwrap();
    (task_id, holder, claim.lease_epoch)
}

fn names(secrets: &[TaskSecretRef]) -> Vec<(&str, SecretScope)> {
    secrets
        .iter()
        .map(|secret| (secret.name.as_str(), secret.scope))
        .collect()
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_gets_its_project_and_owner_secrets_the_project_winning(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let other = project(&store, "p2").await;
    let here = SecretScope::Project(project_id);
    set(&store, ORGANIZATION, "SHARED", SecretExposure::Checks).await;
    set(&store, ORGANIZATION, "ONLY_ORG", SecretExposure::Checks).await;
    set(&store, here, "SHARED", SecretExposure::Harness).await;
    set(&store, here, "ONLY_PROJECT", SecretExposure::Checks).await;
    set(
        &store,
        SecretScope::Project(other),
        "ELSEWHERE",
        SecretExposure::Checks,
    )
    .await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;

    let secrets = store.task_secrets(task_id, holder, epoch).await.unwrap();

    assert_eq!(
        names(&secrets),
        [
            ("ONLY_ORG", ORGANIZATION),
            ("ONLY_PROJECT", here),
            ("SHARED", here),
        ]
    );
    assert_eq!(secrets[2].exposure, SecretExposure::Harness);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn user_secrets_reach_only_the_projects_the_user_owns(pool: PgPool) {
    let store = store(&pool).await;
    let owner = user(&store, "alice").await.id;
    let theirs = store
        .create_project(
            CreateProjectRequest {
                name: "theirs".to_owned(),
                owner: ProjectOwner::User(owner),
            },
            "project-theirs",
        )
        .await
        .unwrap()
        .id;
    let organizations = project(&store, "org-project").await;
    set(
        &store,
        SecretScope::Owner(owner),
        "MINE",
        SecretExposure::Checks,
    )
    .await;

    let (task_id, holder, epoch) = claimed(&store, theirs, "a").await;
    assert_eq!(
        names(&store.task_secrets(task_id, holder, epoch).await.unwrap()),
        [("MINE", SecretScope::Owner(owner))]
    );
    let (task_id, holder, epoch) = claimed(&store, organizations, "b").await;
    assert!(
        store
            .task_secrets(task_id, holder, epoch)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_the_current_lease_holder_gets_the_secrets(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    set(&store, ORGANIZATION, "KEY", SecretExposure::Checks).await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;
    let bystander = agent(&store, project_id, "bystander").await;
    let unclaimed = task(&store, project_id, "unclaimed").await;
    let elsewhere = project(&store, "p2").await;
    let stranger = agent(&store, elsewhere, "stranger").await;

    assert!(matches!(
        store.task_secrets(task_id, holder, epoch + 1).await,
        Err(StorageError::StaleLeaseEpoch)
    ));
    assert!(matches!(
        store.task_secrets(task_id, bystander, epoch).await,
        Err(StorageError::LeaseNotHeld)
    ));
    assert!(matches!(
        store.task_secrets(unclaimed, holder, 1).await,
        Err(StorageError::LeaseNotHeld)
    ));
    assert!(matches!(
        store.task_secrets(task_id, stranger, epoch).await,
        Err(StorageError::TaskNotFound)
    ));

    sqlx::query("UPDATE leases SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        store.task_secrets(task_id, holder, epoch).await,
        Err(StorageError::LeaseExpired)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn setting_replays_by_key_and_updates_by_name(pool: PgPool) {
    let store = store(&pool).await;
    let scope = SecretScope::Project(project(&store, "p1").await);

    let first = store
        .set_secret(
            SecretKey {
                scope,
                environment: None,
                name: name("KEY"),
            },
            SecretExposure::Checks,
            1,
            None,
            "k1",
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .stored_secret_set(scope, None, &name("KEY"), SecretExposure::Checks, "k1")
            .await
            .unwrap(),
        Some(first.clone())
    );
    let replayed = store
        .set_secret(
            SecretKey {
                scope,
                environment: None,
                name: name("KEY"),
            },
            SecretExposure::Checks,
            1,
            None,
            "k1",
        )
        .await
        .unwrap();
    assert_eq!(replayed, first);
    assert!(matches!(
        store
            .set_secret(
                SecretKey {
                    scope,
                    environment: None,
                    name: name("KEY")
                },
                SecretExposure::Harness,
                2,
                None,
                "k1"
            )
            .await,
        Err(StorageError::IdempotencyKeyReused)
    ));

    let updated = store
        .set_secret(
            SecretKey {
                scope,
                environment: None,
                name: name("KEY"),
            },
            SecretExposure::Harness,
            2,
            None,
            "k2",
        )
        .await
        .unwrap();
    assert_eq!(
        (updated.version, updated.exposure, updated.created_at),
        (2, SecretExposure::Harness, first.created_at)
    );
    assert_eq!(store.list_secrets(scope).await.unwrap(), [updated]);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_secret_needs_an_existing_scope(pool: PgPool) {
    let store = store(&pool).await;
    let missing = SecretScope::Project(ProjectId(Uuid::new_v4()));

    assert!(matches!(
        store
            .set_secret(
                SecretKey {
                    scope: missing,
                    environment: None,
                    name: name("KEY")
                },
                SecretExposure::Checks,
                1,
                None,
                "k"
            )
            .await,
        Err(StorageError::ProjectNotFound)
    ));
    assert!(matches!(
        store.list_secrets(missing).await,
        Err(StorageError::ProjectNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn deleting_forgets_the_secret_once(pool: PgPool) {
    let store = store(&pool).await;
    let scope = SecretScope::Project(project(&store, "p1").await);
    set(&store, scope, "KEY", SecretExposure::Checks).await;

    let deleted = store
        .delete_secret(scope, None, name("KEY"), None, "d1")
        .await
        .unwrap();
    assert_eq!(deleted.name, name("KEY"));
    assert_eq!(
        store
            .stored_secret_delete(scope, None, &name("KEY"), "d1")
            .await
            .unwrap(),
        Some(deleted)
    );
    assert!(store.list_secrets(scope).await.unwrap().is_empty());
    assert!(matches!(
        store
            .delete_secret(scope, None, name("KEY"), None, "d2")
            .await,
        Err(StorageError::SecretNotFound)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn reads_and_changes_reach_the_change_log_without_values(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    set(
        &store,
        SecretScope::Project(project_id),
        "KEY",
        SecretExposure::Checks,
    )
    .await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;

    store
        .record_secret_read(task_id, holder, epoch, None, &[name("KEY")])
        .await
        .unwrap();

    let logged: Vec<(String, String)> = sqlx::query_as(
        "SELECT table_name, operation FROM change_log
         WHERE table_name IN ('secrets', 'secret_reads') ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        logged,
        [
            ("secrets".to_owned(), "secrets.set".to_owned()),
            ("secret_reads".to_owned(), "secrets.read".to_owned()),
        ]
    );
    let read: Vec<String> = sqlx::query_scalar("SELECT names FROM secret_reads WHERE task_id = $1")
        .bind(task_id.0)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(read, ["KEY"]);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_scope_with_secrets_is_deleted_only_with_force(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    set(&store, ORGANIZATION, "ORG_KEY", SecretExposure::Checks).await;
    set(
        &store,
        SecretScope::Project(project_id),
        "KEY",
        SecretExposure::Checks,
    )
    .await;

    assert_eq!(
        store.secrets_under(ORGANIZATION).await.unwrap(),
        [
            SecretKey {
                scope: SecretScope::Project(project_id),
                environment: None,
                name: name("KEY"),
            },
            SecretKey {
                scope: ORGANIZATION,
                environment: None,
                name: name("ORG_KEY"),
            },
        ]
    );
    assert!(matches!(
        store.delete_project(project_id, false, "delete").await,
        Err(StorageError::ResourceHasDependents)
    ));
    store
        .delete_organization(OrganizationId(Uuid::nil()), true, "force")
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM secrets")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

fn environment(value: &str) -> EnvironmentName {
    EnvironmentName::new(value).unwrap()
}

async fn set_in(store: &Store, scope: SecretScope, env: Option<&str>, secret: &str) {
    store
        .set_secret(
            SecretKey {
                scope,
                environment: env.map(environment),
                name: name(secret),
            },
            SecretExposure::Checks,
            1,
            None,
            &format!("set-{scope:?}-{env:?}-{secret}"),
        )
        .await
        .unwrap();
}

async fn repository_of(pool: &PgPool, task_id: TaskId) -> RepositoryId {
    RepositoryId(
        sqlx::query_scalar("SELECT repository_id FROM tasks WHERE id = $1")
            .bind(task_id.0)
            .fetch_one(pool)
            .await
            .unwrap(),
    )
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_secret_beats_its_projects(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;
    let repository = SecretScope::Repository(repository_of(&pool, task_id).await);
    let other_repository =
        SecretScope::Repository(common::repository(&store, project_id, "b").await);
    set(
        &store,
        SecretScope::Project(project_id),
        "KEY",
        SecretExposure::Checks,
    )
    .await;
    set(&store, repository, "KEY", SecretExposure::Harness).await;
    set(
        &store,
        other_repository,
        "ELSEWHERE",
        SecretExposure::Checks,
    )
    .await;

    let secrets = store.task_secrets(task_id, holder, epoch).await.unwrap();

    assert_eq!(names(&secrets), [("KEY", repository)]);
    assert_eq!(secrets[0].exposure, SecretExposure::Harness);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_environment_reaches_agents_only_when_its_access_says_so(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;
    let repository = SecretScope::Repository(repository_of(&pool, task_id).await);
    let here = SecretScope::Project(project_id);
    set(&store, here, "BASE", SecretExposure::Checks).await;
    set_in(&store, here, Some("test"), "DATABASE_URL").await;
    set_in(&store, repository, Some("test"), "BASE").await;
    sqlx::query("UPDATE repositories SET agent_environment = 'test' WHERE id = $1")
        .bind(repository.id())
        .execute(&pool)
        .await
        .unwrap();
    let delivered = |store: &Store| {
        let store = store.clone();
        async move {
            store
                .task_secrets(task_id, holder, epoch)
                .await
                .unwrap()
                .into_iter()
                .map(|secret| (secret.name.to_string(), secret.environment.is_some()))
                .collect::<Vec<_>>()
        }
    };

    // Defaults keep agents out of a new environment: only the base layer.
    assert_eq!(delivered(&store).await, [("BASE".to_owned(), false)]);

    for (access, reaches) in [
        ("write", false),
        ("read", true),
        ("read_write", true),
        ("none", false),
    ] {
        sqlx::query(
            "UPDATE environments SET agent_secrets = $1, require_trusted_host = FALSE
             WHERE name = 'test'",
        )
        .bind(access)
        .execute(&pool)
        .await
        .unwrap();
        let expected: Vec<(String, bool)> = if reaches {
            vec![("BASE".to_owned(), true), ("DATABASE_URL".to_owned(), true)]
        } else {
            vec![("BASE".to_owned(), false)]
        };
        assert_eq!(delivered(&store).await, expected, "agent access `{access}`");
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_task_chooses_its_environment_over_the_repositorys(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (task_id, holder, epoch) = claimed(&store, project_id, "a").await;
    let here = SecretScope::Project(project_id);
    set_in(&store, here, Some("test"), "FROM_TEST").await;
    set_in(&store, here, Some("ci"), "FROM_CI").await;
    sqlx::query("UPDATE environments SET agent_secrets = 'read', require_trusted_host = FALSE")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE repositories SET agent_environment = 'test'")
        .execute(&pool)
        .await
        .unwrap();
    let delivered = async |store: &Store| -> Vec<String> {
        store
            .task_secrets(task_id, holder, epoch)
            .await
            .unwrap()
            .iter()
            .map(|secret| secret.name.to_string())
            .collect()
    };
    assert_eq!(delivered(&store).await, ["FROM_TEST"]);

    sqlx::query("UPDATE tasks SET environment = 'ci' WHERE id = $1")
        .bind(task_id.0)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(delivered(&store).await, ["FROM_CI"]);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn every_change_to_an_environment_raises_its_revision(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let here = SecretScope::Project(project_id);
    let revision = || async {
        sqlx::query_scalar::<_, i64>("SELECT revision FROM environments WHERE name = 'test'")
            .fetch_one(&pool)
            .await
            .unwrap()
    };

    set_in(&store, here, Some("test"), "A").await;
    assert_eq!(revision().await, 1);
    set_in(&store, here, Some("test"), "B").await;
    assert_eq!(revision().await, 2);
    store
        .delete_secret(here, Some(environment("test")), name("A"), None, "delete-a")
        .await
        .unwrap();
    assert_eq!(revision().await, 3);

    // The base layer has no record to raise, and a second environment has its own.
    set_in(&store, here, None, "C").await;
    set_in(&store, here, Some("ci"), "A").await;
    assert_eq!(revision().await, 3);
    assert!(
        store
            .delete_secret(
                here,
                Some(environment("ci")),
                name("MISSING"),
                None,
                "missing"
            )
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_forced_delete_takes_repository_secrets_and_environments_with_it(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let repository = SecretScope::Repository(common::repository(&store, project_id, "r").await);
    set_in(&store, repository, Some("test"), "KEY").await;

    assert_eq!(
        store
            .secrets_under(SecretScope::Project(project_id))
            .await
            .unwrap(),
        [SecretKey {
            scope: repository,
            environment: Some(environment("test")),
            name: name("KEY"),
        }]
    );
    assert!(matches!(
        store.delete_project(project_id, false, "plain").await,
        Err(StorageError::ResourceHasDependents)
    ));
    store
        .delete_project(project_id, true, "forced")
        .await
        .unwrap();
    for table in ["secrets", "environments", "variables"] {
        let left: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}
