//! Task dependencies against a real PostgreSQL: a task waits on the tasks it
//! depends on, the graph stays acyclic, and claims wait for prerequisites.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, CreateAgentRequest, CreateProjectRequest,
    CreateRepositoryRequest, CreateTaskRequest, ListDependenciesQuery, OrganizationId, ProjectId,
    ProjectOwner, TaskId,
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
                title: format!("task {key}"),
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

async fn agent(store: &Store, project_id: ProjectId) -> AgentPrincipal {
    let agent = store
        .create_agent(
            project_id,
            CreateAgentRequest {
                name: "builder".to_owned(),
                ..CreateAgentRequest::default()
            },
            None,
            "agent",
        )
        .await
        .unwrap();
    AgentPrincipal {
        agent_id: agent.id,
        project_id,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_task_cannot_be_claimed_until_what_it_depends_on_completed(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "acme").await;
    let (schema, api) = (
        task(&store, project, "schema").await,
        task(&store, project, "api").await,
    );
    let holder = agent(&store, project).await;
    store
        .add_dependency(api, schema, None, "depend")
        .await
        .unwrap();

    let waiting = store
        .claim_task(
            api,
            holder,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim-1",
        )
        .await;
    assert!(matches!(
        waiting,
        Err(StorageError::TaskWaitsOnDependencies)
    ));

    sqlx::query("UPDATE tasks SET status = 'completed' WHERE id = $1")
        .bind(schema.0)
        .execute(&pool)
        .await
        .unwrap();
    let claimed = store
        .claim_task(
            api,
            holder,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim-2",
        )
        .await;
    assert!(claimed.is_ok(), "{claimed:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_dependency_that_closes_a_cycle_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project = project(&store, "acme").await;
    let [a, b, c] = [
        task(&store, project, "a").await,
        task(&store, project, "b").await,
        task(&store, project, "c").await,
    ];
    store.add_dependency(b, a, None, "b-a").await.unwrap();
    store.add_dependency(c, b, None, "c-b").await.unwrap();

    for (task, on, key) in [(a, c, "a-c"), (a, b, "a-b"), (a, a, "a-a")] {
        let result = store.add_dependency(task, on, None, key).await;
        assert!(
            matches!(result, Err(StorageError::DependencyCycle)),
            "{key}: {result:?}"
        );
    }
    assert!(
        store.add_dependency(c, a, None, "c-a").await.is_ok(),
        "a shortcut is not a cycle"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn dependencies_stay_within_a_project_and_are_listed_with_their_tasks(pool: PgPool) {
    let store = store(&pool).await;
    let (acme, globex) = (
        project(&store, "acme").await,
        project(&store, "globex").await,
    );
    let (schema, api) = (
        task(&store, acme, "schema").await,
        task(&store, acme, "api").await,
    );
    let elsewhere = task(&store, globex, "elsewhere").await;
    store
        .add_dependency(api, schema, None, "depend")
        .await
        .unwrap();

    assert!(matches!(
        store.add_dependency(api, elsewhere, None, "across").await,
        Err(StorageError::DependencyAcrossProjects)
    ));
    let listed = store
        .list_dependencies(&ListDependenciesQuery {
            project_id: Some(acme),
            ..ListDependenciesQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(listed.dependencies.len(), 1);
    assert_eq!(listed.dependencies[0].depends_on_task_id, schema);
    assert_eq!(listed.tasks.len(), 2);
    let other = store
        .list_dependencies(&ListDependenciesQuery {
            project_id: Some(globex),
            ..ListDependenciesQuery::default()
        })
        .await
        .unwrap();
    assert!(other.dependencies.is_empty());

    store
        .remove_dependency(api, schema, None, "undepend")
        .await
        .unwrap();
    assert!(matches!(
        store
            .remove_dependency(api, schema, None, "undepend-2")
            .await,
        Err(StorageError::DependencyNotFound)
    ));
}
