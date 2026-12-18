//! Fixtures shared by the storage integration tests: the organization every
//! project belongs to, and the project, repository, task, and agent built on
//! it. A test that needs more than these builds it on top of them.
//!
//! Requires `DATABASE_URL` like the tests that include it; see
//! `docs/LOCAL_DEVELOPMENT.md`.

use magentos_contracts::{
    AgentPrincipal, CreateAgentRequest, CreateProjectRequest, CreateRepositoryRequest,
    CreateTaskRequest, OrganizationId, ProjectId, ProjectOwner, RepositoryId, TaskId,
};
use magentos_storage::Store;
use sqlx::PgPool;
use uuid::Uuid;

/// The baseline commit of the tasks these fixtures create.
pub const BASE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Creates the nil-UUID organization that owns every project here, unless it
/// already exists.
pub async fn organization(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO organizations (id, name) VALUES ($1, 'test-organization')
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(Uuid::nil())
    .execute(pool)
    .await
    .unwrap();
}

/// A store over `pool`, with the organization in place.
pub async fn store(pool: &PgPool) -> Store {
    organization(pool).await;
    Store::new(pool.clone())
}

/// A project `name` of the organization.
pub async fn project(store: &Store, name: &str) -> ProjectId {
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

/// A repository of `project_id`, named and keyed after `key`.
pub async fn repository(store: &Store, project_id: ProjectId, key: &str) -> RepositoryId {
    store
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
        .unwrap()
        .id
}

/// A ready task in a repository of its own in `project_id`.
pub async fn task(store: &Store, project_id: ProjectId, key: &str) -> TaskId {
    let repository_id = repository(store, project_id, key).await;
    store
        .create_task(
            CreateTaskRequest {
                parent_task_id: None,
                kind: None,
                assigned_agent_id: None,
                repository_id,
                title: format!("task {key}"),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            &format!("task-{key}"),
        )
        .await
        .unwrap()
        .id
}

/// An agent `name` registered in `project_id`.
pub async fn agent(store: &Store, project_id: ProjectId, name: &str) -> AgentPrincipal {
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

/// What [`seeded`] created.
pub struct Seeded {
    pub project: ProjectId,
    pub repository: RepositoryId,
    pub task: TaskId,
}

/// One project with one repository and one ready task, under the keys `seed-*`.
/// The organization must exist.
pub async fn seeded(store: &Store) -> Seeded {
    let project = project(store, "seed").await;
    let repository = repository(store, project, "seed").await;
    let task = store
        .create_task(
            CreateTaskRequest {
                parent_task_id: None,
                kind: None,
                assigned_agent_id: None,
                repository_id: repository,
                title: "seed task".to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            "seed-task",
        )
        .await
        .unwrap()
        .id;
    Seeded {
        project,
        repository,
        task,
    }
}

/// [`seeded`] on a new store over `pool`, organization included.
pub async fn seed(pool: &PgPool) -> (Store, Seeded) {
    let store = store(pool).await;
    let seeded = seeded(&store).await;
    (store, seeded)
}

/// The task of [`seeded`] alone.
pub async fn seed_task(store: &Store) -> TaskId {
    seeded(store).await.task
}

/// An invited account of the identity service named `name`, as its events
/// describe it.
pub fn account(name: &str) -> magentos_contracts::AccountResponse {
    let id = Uuid::new_v4();
    magentos_contracts::AccountResponse {
        id: magentos_contracts::UserId(id),
        mrn: magentos_contracts::Mrn::new("user", id),
        email: Some(format!("{name}@example.com")),
        display_name: name.to_owned(),
        status: magentos_contracts::AccountStatus::Invited,
        instance_role: magentos_contracts::InstanceRole::Member,
        created_at: chrono::Utc::now(),
        activated_at: None,
        disabled_at: None,
    }
}

/// A user, as the identity service's events create one.
pub async fn user(store: &Store, name: &str) -> magentos_contracts::UserResponse {
    store.provision_user(&account(name)).await.unwrap()
}
