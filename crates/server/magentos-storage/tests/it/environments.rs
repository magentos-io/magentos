//! The schema of environments, variables, and environment-scoped secrets:
//! what it refuses, and that changes are logged.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{project, repository, store};
use sqlx::PgPool;
use uuid::Uuid;

async fn insert_environment(pool: &PgPool, project: Uuid, name: &str) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO environments (id, project_id, name) VALUES ($1, $2, $3)")
        .bind(Uuid::new_v4())
        .bind(project)
        .bind(name)
        .execute(pool)
        .await
        .map(|_| ())
}

async fn insert_variable(
    pool: &PgPool,
    repository: Uuid,
    environment: Option<&str>,
    name: &str,
    value: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO variables (id, repository_id, environment, name, value)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::new_v4())
    .bind(repository)
    .bind(environment)
    .bind(name)
    .bind(value)
    .execute(pool)
    .await
    .map(|_| ())
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_environment_has_one_name_per_scope_and_agents_get_nothing_by_default(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "alpha").await.0;
    insert_environment(&pool, project, "test").await.unwrap();
    assert!(insert_environment(&pool, project, "test").await.is_err());
    assert!(insert_environment(&pool, project, "Test").await.is_err());
    assert!(insert_environment(&pool, project, "1st").await.is_err());

    let (variables, secrets, trusted, revision): (String, String, bool, i64) = sqlx::query_as(
        "SELECT agent_variables, agent_secrets, require_trusted_host, revision FROM environments",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (variables.as_str(), secrets.as_str(), trusted, revision),
        ("none", "none", true, 1)
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_environment_belongs_to_exactly_one_scope(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "alpha").await;
    let project = project_id.0;
    let repository = repository(&store, project_id, "r").await.0;
    let both = sqlx::query(
        "INSERT INTO environments (id, project_id, repository_id, name) VALUES ($1, $2, $3, 'test')",
    )
    .bind(Uuid::new_v4())
    .bind(project)
    .bind(repository)
    .execute(&pool)
    .await;
    assert!(both.is_err());
    let none = sqlx::query("INSERT INTO environments (id, name) VALUES ($1, 'test')")
        .bind(Uuid::new_v4())
        .execute(&pool)
        .await;
    assert!(none.is_err());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_variable_name_is_unique_per_scope_and_environment(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "alpha").await;
    let repository = repository(&store, project, "r").await.0;

    insert_variable(&pool, repository, None, "RUST_LOG", "info")
        .await
        .unwrap();
    insert_variable(&pool, repository, Some("test"), "RUST_LOG", "debug")
        .await
        .unwrap();
    insert_variable(&pool, repository, Some("ci"), "RUST_LOG", "warn")
        .await
        .unwrap();
    assert!(
        insert_variable(&pool, repository, None, "RUST_LOG", "x")
            .await
            .is_err()
    );
    assert!(
        insert_variable(&pool, repository, Some("test"), "RUST_LOG", "x")
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_schema_refuses_bad_variables(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "alpha").await;
    let repository = repository(&store, project, "r").await.0;

    assert!(
        insert_variable(&pool, repository, None, "lower", "x")
            .await
            .is_err()
    );
    assert!(
        insert_variable(&pool, repository, Some("Bad Name"), "A", "x")
            .await
            .is_err()
    );
    assert!(
        insert_variable(&pool, repository, None, "A", "nul\u{0}byte")
            .await
            .is_err()
    );
    assert!(
        insert_variable(&pool, repository, None, "A", &"x".repeat(65537))
            .await
            .is_err()
    );
    insert_variable(&pool, repository, None, "A", &"x".repeat(65536))
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn secrets_reach_repositories_and_environments(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "alpha").await;
    let repository = repository(&store, project, "r").await.0;
    let insert = |environment: Option<&'static str>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO secrets (id, repository_id, environment, name, exposure, version)
                 VALUES ($1, $2, $3, 'TOKEN', 'checks', 1)",
            )
            .bind(Uuid::new_v4())
            .bind(repository)
            .bind(environment)
            .execute(&pool)
            .await
        }
    };
    insert(None).await.unwrap();
    insert(Some("test")).await.unwrap();
    assert!(insert(None).await.is_err());
    assert!(insert(Some("test")).await.is_err());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn variable_changes_are_logged_with_their_repository(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "alpha").await;
    let repository = repository(&store, project, "r").await.0;
    insert_variable(&pool, repository, Some("test"), "A", "1")
        .await
        .unwrap();

    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE table_name = 'variables' AND $1 = ANY(resources)",
    )
    .bind(repository)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(logged, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_repository_sets_keeps_and_clears_its_agent_environment(pool: PgPool) {
    use magentos_contracts::UpdateRepositoryRequest;

    let store = store(&pool).await;
    let project_id = project(&store, "alpha").await;
    let repository_id = repository(&store, project_id, "a").await;
    let update = |request: UpdateRepositoryRequest, key: &'static str| {
        let store = store.clone();
        async move {
            store
                .update_repository(repository_id, request, None, key)
                .await
                .unwrap()
        }
    };

    let set = update(
        UpdateRepositoryRequest {
            agent_environment: Some("test".to_owned()),
            ..UpdateRepositoryRequest::default()
        },
        "set",
    )
    .await;
    assert_eq!(set.agent_environment.unwrap().as_str(), "test");

    // An update that does not mention it keeps it.
    let kept = update(
        UpdateRepositoryRequest {
            required_approvals: Some(2),
            ..UpdateRepositoryRequest::default()
        },
        "keep",
    )
    .await;
    assert_eq!(kept.agent_environment.unwrap().as_str(), "test");

    // An empty value clears it.
    let cleared = update(
        UpdateRepositoryRequest {
            agent_environment: Some(String::new()),
            ..UpdateRepositoryRequest::default()
        },
        "clear",
    )
    .await;
    assert!(cleared.agent_environment.is_none());

    // A name that is no environment name is refused.
    let refused = store
        .update_repository(
            repository_id,
            UpdateRepositoryRequest {
                agent_environment: Some("Not Valid".to_owned()),
                ..UpdateRepositoryRequest::default()
            },
            None,
            "bad",
        )
        .await;
    assert!(refused.is_err());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn every_change_leaves_a_revision_and_a_rollback_restores_variables(pool: PgPool) {
    use magentos_contracts::{
        EnvironmentName, PutEnvironmentRequest, SecretExposure, SecretName, SecretScope,
        SetVariableRequest, VariableAccess,
    };

    let store = store(&pool).await;
    let project_id = project(&store, "alpha").await;
    let scope = SecretScope::Project(project_id);
    let test = EnvironmentName::new("test").unwrap();
    let set = |name: &'static str, value: &'static str, key: &'static str| {
        let (store, test) = (store.clone(), test.clone());
        async move {
            store
                .set_variable(
                    scope,
                    Some(test),
                    SecretName::new(name).unwrap(),
                    SetVariableRequest {
                        value: value.to_owned(),
                        exposure: SecretExposure::Harness,
                    },
                    None,
                    key,
                )
                .await
                .unwrap()
        }
    };

    // Revision 1: the environment exists, closed to agents.
    store
        .put_environment(
            scope,
            test.clone(),
            PutEnvironmentRequest::default(),
            None,
            "put",
        )
        .await
        .unwrap();
    // Revision 2: one variable. Revision 3: its value changes.
    set("RUST_LOG", "info", "v1").await;
    set("RUST_LOG", "debug", "v2").await;
    // Revision 4: a second variable, and agents may read.
    set("EXTRA", "x", "v3").await;
    store
        .put_environment(
            scope,
            test.clone(),
            PutEnvironmentRequest {
                agent_variables: Some(VariableAccess::Read),
                ..PutEnvironmentRequest::default()
            },
            None,
            "open",
        )
        .await
        .unwrap();

    let revisions = store
        .list_environment_revisions(scope, &test)
        .await
        .unwrap();
    let numbers: Vec<i64> = revisions.iter().map(|r| r.revision).collect();
    assert_eq!(numbers, [5, 4, 3, 2, 1], "newest first");

    let second = store
        .get_environment_revision(scope, &test, 2)
        .await
        .unwrap();
    assert_eq!(second.snapshot.variables.len(), 1);
    assert_eq!(second.snapshot.variables[0].value, "info");

    // Rolling back to revision 3 drops EXTRA, restores the value, and closes
    // the environment again, as a new revision.
    let restored = store
        .rollback_environment(scope, test.clone(), 3, None, "rollback")
        .await
        .unwrap();
    assert_eq!(restored.revision, 6);
    assert_eq!(restored.agent_variables, VariableAccess::None);
    let variables = store.list_variables(scope).await.unwrap();
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0].name.as_str(), "RUST_LOG");
    assert_eq!(variables[0].value, "debug");

    assert!(
        store
            .rollback_environment(scope, test, 99, None, "missing")
            .await
            .is_err()
    );
}
