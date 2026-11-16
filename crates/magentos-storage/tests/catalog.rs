//! Organising the catalog against a real PostgreSQL: renames keep names
//! unique, groups never move under themselves, and moving a project or a
//! repository detaches only what the new place may not use.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, ConnectionId, CreateAgentRequest, CreateGroupRequest,
    CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, CreateUserRequest,
    MoveGroupRequest, MoveProjectRequest, MoveRepositoryRequest, OrganizationId, ProjectId,
    ProjectOwner, RenameRequest, RepositoryId, ResourceKind, TaskId, UpdateProjectRequest,
    UpdateRepositoryRequest, UserId,
};
use magentos_storage::{StorageError, Store};
use sqlx::PgPool;
use uuid::Uuid;

async fn store(pool: &PgPool) -> Store {
    for (id, name) in [(Uuid::nil(), "acme"), (Uuid::max(), "globex")] {
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(id)
            .bind(name)
            .execute(pool)
            .await
            .unwrap();
    }
    Store::new(pool.clone())
}

const ACME: OrganizationId = OrganizationId(Uuid::nil());
const GLOBEX: OrganizationId = OrganizationId(Uuid::max());

fn rename(name: &str) -> RenameRequest {
    RenameRequest {
        name: name.to_owned(),
    }
}

async fn project(store: &Store, name: &str, owner: OrganizationId) -> ProjectId {
    store
        .create_project(
            CreateProjectRequest {
                name: name.to_owned(),
                owner: ProjectOwner::Organization(owner),
            },
            &format!("project-{name}"),
        )
        .await
        .unwrap()
        .id
}

async fn repository(store: &Store, project_id: ProjectId, name: &str) -> RepositoryId {
    store
        .create_repository(
            CreateRepositoryRequest {
                project_id,
                name: name.to_owned(),
                git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            &format!("repository-{name}-{}", project_id.0),
        )
        .await
        .unwrap()
        .id
}

async fn task(store: &Store, repository_id: RepositoryId, title: &str) -> TaskId {
    store
        .create_task(
            CreateTaskRequest {
                repository_id,
                title: title.to_owned(),
                base_sha: "a".repeat(40),
                description: None,
                priority: None,
                external_link: None,
            },
            &format!("task-{title}"),
        )
        .await
        .unwrap()
        .id
}

/// A public connection owned by an organisation or a project.
async fn connection(pool: &PgPool, owner: &str, owner_id: Uuid, name: &str) -> ConnectionId {
    let id = Uuid::new_v4();
    sqlx::query(&format!(
        "INSERT INTO connections (id, {owner}, provider, auth_method, name, status)
         VALUES ($1, $2, 'generic_git', 'public', $3, 'active')"
    ))
    .bind(id)
    .bind(owner_id)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    ConnectionId(id)
}

async fn use_connection(pool: &PgPool, repository_id: RepositoryId, connection_id: ConnectionId) {
    sqlx::query("UPDATE repositories SET connection_id = $2 WHERE id = $1")
        .bind(repository_id.0)
        .bind(connection_id.0)
        .execute(pool)
        .await
        .unwrap();
}

async fn link(pool: &PgPool, task_id: TaskId, connection_id: ConnectionId, external_id: &str) {
    sqlx::query(
        "INSERT INTO task_external_links (task_id, provider, connection_id, external_id)
         VALUES ($1, 'generic_git', $2, $3)",
    )
    .bind(task_id.0)
    .bind(connection_id.0)
    .bind(external_id)
    .execute(pool)
    .await
    .unwrap();
}

async fn count(pool: &PgPool, query: &str, id: Uuid) -> i64 {
    sqlx::query_scalar(query)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rename_keeps_names_unique_and_replays(pool: PgPool) {
    let store = store(&pool).await;

    let renamed = store
        .rename_organization(ACME, rename("acme-corp"), None, "rename")
        .await
        .unwrap();
    let replay = store
        .rename_organization(ACME, rename("acme-corp"), None, "rename")
        .await
        .unwrap();
    let taken = store
        .rename_organization(ACME, rename("globex"), None, "taken")
        .await;
    let missing = store
        .rename_organization(OrganizationId(Uuid::new_v4()), rename("x"), None, "missing")
        .await;
    let blank = store
        .rename_organization(ACME, rename("  "), None, "blank")
        .await;

    assert_eq!(renamed.name, "acme-corp");
    assert_eq!(replay.name, "acme-corp");
    assert!(matches!(taken, Err(StorageError::NameTaken)));
    assert!(matches!(missing, Err(StorageError::OrganizationNotFound)));
    assert!(matches!(blank, Err(StorageError::InvalidRequest(_))));
}

#[sqlx::test(migrations = "../../migrations")]
async fn users_groups_and_connections_can_be_renamed(pool: PgPool) {
    let store = store(&pool).await;
    let user = store
        .create_user(
            CreateUserRequest {
                name: "alice".to_owned(),
            },
            "user",
        )
        .await
        .unwrap();
    let group = |name: &str| CreateGroupRequest {
        organization_id: ACME,
        parent_group_id: None,
        name: name.to_owned(),
    };
    let platform = store
        .create_group(group("platform"), None, "platform")
        .await
        .unwrap();
    store.create_group(group("web"), None, "web").await.unwrap();
    let github = connection(&pool, "organization_id", ACME.0, "github").await;

    let user = store
        .rename_user(user.id, rename("alice.b"), None, "rename-user")
        .await
        .unwrap();
    let clash = store
        .rename_group(platform.id, rename("web"), None, "clash")
        .await;
    let group = store
        .rename_group(platform.id, rename("infra"), None, "rename-group")
        .await
        .unwrap();
    let connection = store
        .rename_connection(github, rename("github-acme"), None, "rename-connection")
        .await
        .unwrap();

    assert_eq!(user.name, "alice.b");
    assert!(matches!(clash, Err(StorageError::GroupNameTaken)));
    assert_eq!(group.name, "infra");
    assert_eq!(connection.name, "github-acme");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_project_and_a_repository_can_be_edited(pool: PgPool) {
    let store = store(&pool).await;
    let app = project(&store, "app", ACME).await;
    let web = repository(&store, app, "web").await;
    repository(&store, app, "api").await;

    let project = store
        .update_project(
            app,
            UpdateProjectRequest {
                name: Some("storefront".to_owned()),
                max_lease_seconds: None,
            },
            None,
            "project",
        )
        .await
        .unwrap();
    let edited = store
        .update_repository(
            web,
            UpdateRepositoryRequest {
                name: Some("site".to_owned()),
                git_remote_url: Some("https://example.com/site.git".parse().unwrap()),
                default_ref: Some("trunk".to_owned()),
                ..UpdateRepositoryRequest::default()
            },
            None,
            "repository",
        )
        .await
        .unwrap();
    let clash = store
        .update_repository(
            web,
            UpdateRepositoryRequest {
                name: Some("api".to_owned()),
                ..UpdateRepositoryRequest::default()
            },
            None,
            "clash",
        )
        .await;

    assert_eq!(project.name, "storefront");
    assert_eq!(project.max_lease_seconds, 300);
    assert_eq!(edited.name, "site");
    assert_eq!(
        edited.git_remote_url.as_str(),
        "https://example.com/site.git"
    );
    assert_eq!(edited.default_ref, "refs/heads/trunk");
    assert_eq!(edited.required_approvals, 1);
    assert!(matches!(clash, Err(StorageError::NameTaken)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_group_moves_within_its_organisation_but_never_under_itself(pool: PgPool) {
    let store = store(&pool).await;
    let group = |organization_id, parent: Option<_>, name: &str| CreateGroupRequest {
        organization_id,
        parent_group_id: parent,
        name: name.to_owned(),
    };
    let platform = store
        .create_group(group(ACME, None, "platform"), None, "platform")
        .await
        .unwrap()
        .id;
    let web = store
        .create_group(group(ACME, Some(platform), "web"), None, "web")
        .await
        .unwrap()
        .id;
    let design = store
        .create_group(group(ACME, None, "design"), None, "design")
        .await
        .unwrap()
        .id;
    let elsewhere = store
        .create_group(group(GLOBEX, None, "ops"), None, "ops")
        .await
        .unwrap()
        .id;
    let under = |parent| MoveGroupRequest {
        parent_group_id: parent,
    };

    let cycle = store
        .move_group(platform, under(Some(web)), None, "cycle")
        .await;
    let itself = store
        .move_group(platform, under(Some(platform)), None, "itself")
        .await;
    let foreign = store
        .move_group(web, under(Some(elsewhere)), None, "foreign")
        .await;
    let moved = store
        .move_group(web, under(Some(design)), None, "move")
        .await
        .unwrap();
    let top = store
        .move_group(web, under(None), None, "top")
        .await
        .unwrap();

    assert!(matches!(cycle, Err(StorageError::GroupCycle)));
    assert!(matches!(itself, Err(StorageError::GroupCycle)));
    assert!(matches!(foreign, Err(StorageError::GroupNotFound)));
    assert_eq!(moved.parent_group_id, Some(design));
    assert_eq!(top.parent_group_id, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_project_move_detaches_what_its_new_owner_may_not_use(pool: PgPool) {
    let store = store(&pool).await;
    let app = project(&store, "app", ACME).await;
    let web = repository(&store, app, "web").await;
    let api = repository(&store, app, "api").await;
    let acme_github = connection(&pool, "organization_id", ACME.0, "github").await;
    let own = connection(&pool, "project_id", app.0, "own").await;
    use_connection(&pool, web, acme_github).await;
    use_connection(&pool, api, own).await;
    let linked = task(&store, web, "linked").await;
    link(&pool, linked, acme_github, "ACME-1").await;
    let owner = ProjectOwner::Organization(GLOBEX);

    let preview = store.preview_project_move(app, &owner).await.unwrap();
    let refused = store
        .move_project(
            app,
            MoveProjectRequest {
                owner: owner.clone(),
                force: false,
            },
            None,
            "refused",
        )
        .await;
    let moved = store
        .move_project(
            app,
            MoveProjectRequest {
                owner: owner.clone(),
                force: true,
            },
            None,
            "forced",
        )
        .await
        .unwrap();
    let project = store.get_project(app).await.unwrap();

    assert!(preview.blockers.is_empty());
    let detached: Vec<_> = preview
        .detached
        .iter()
        .map(|detached| (detached.resource, detached.id))
        .collect();
    assert_eq!(
        detached,
        [
            (ResourceKind::Repository, web.0),
            (ResourceKind::Task, linked.0)
        ]
    );
    assert!(matches!(refused, Err(StorageError::MoveDetaches(2))));
    assert_eq!(moved, preview);
    assert_eq!(project.owner, Some(owner));
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM repositories WHERE id = $1 AND connection_id IS NULL",
            web.0
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM repositories WHERE id = $1 AND connection_id IS NOT NULL",
            api.0
        )
        .await,
        1,
        "the project's own connection moves with it"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM task_external_links WHERE task_id = $1",
            linked.0
        )
        .await,
        0
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_project_cannot_move_to_its_own_owner_or_nobody(pool: PgPool) {
    let store = store(&pool).await;
    let app = project(&store, "app", ACME).await;

    let same = store
        .preview_project_move(app, &ProjectOwner::Organization(ACME))
        .await
        .unwrap();
    let nobody = store
        .preview_project_move(app, &ProjectOwner::User(UserId(Uuid::new_v4())))
        .await;

    assert_eq!(same.blockers.len(), 1);
    assert!(matches!(nobody, Err(StorageError::UserNotFound)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_repository_move_cuts_dependencies_across_projects(pool: PgPool) {
    let store = store(&pool).await;
    let app = project(&store, "app", ACME).await;
    let shop = project(&store, "shop", ACME).await;
    let web = repository(&store, app, "web").await;
    let api = repository(&store, app, "api").await;
    let acme_github = connection(&pool, "organization_id", ACME.0, "github").await;
    let own = connection(&pool, "project_id", app.0, "own").await;
    use_connection(&pool, web, own).await;
    let page = task(&store, web, "page").await;
    let style = task(&store, web, "style").await;
    let schema = task(&store, api, "schema").await;
    link(&pool, style, acme_github, "ACME-2").await;
    store
        .add_dependency(page, schema, None, "across")
        .await
        .unwrap();
    store
        .add_dependency(style, page, None, "within")
        .await
        .unwrap();

    let refused = store
        .move_repository(
            web,
            MoveRepositoryRequest {
                project_id: shop,
                force: false,
            },
            None,
            "refused",
        )
        .await;
    let report = store
        .move_repository(
            web,
            MoveRepositoryRequest {
                project_id: shop,
                force: true,
            },
            None,
            "forced",
        )
        .await
        .unwrap();
    let moved = store.get_repository(web).await.unwrap();

    assert!(matches!(refused, Err(StorageError::MoveDetaches(2))));
    let detached: Vec<_> = report
        .detached
        .iter()
        .map(|detached| (detached.resource, detached.id))
        .collect();
    assert_eq!(
        detached,
        [
            (ResourceKind::Repository, web.0),
            (ResourceKind::Task, page.0)
        ],
        "the organisation's connection still serves the tracker link"
    );
    assert_eq!(moved.project_id, shop);
    assert_eq!(moved.connection_id, None);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM task_dependencies WHERE task_id = $1",
            page.0
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM task_dependencies WHERE task_id = $1",
            style.0
        )
        .await,
        1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_repository_cannot_move_while_leased_or_into_a_name_clash(pool: PgPool) {
    let store = store(&pool).await;
    let app = project(&store, "app", ACME).await;
    let shop = project(&store, "shop", ACME).await;
    let web = repository(&store, app, "web").await;
    repository(&store, shop, "web").await;
    let leased = task(&store, web, "leased").await;
    let agent = store
        .create_agent(
            app,
            CreateAgentRequest {
                name: "builder".to_owned(),
                ..CreateAgentRequest::default()
            },
            None,
            "agent",
        )
        .await
        .unwrap();
    store
        .claim_task(
            leased,
            AgentPrincipal {
                agent_id: agent.id,
                project_id: app,
            },
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            "claim",
        )
        .await
        .unwrap();

    let preview = store.preview_repository_move(web, shop).await.unwrap();
    let refused = store
        .move_repository(
            web,
            MoveRepositoryRequest {
                project_id: shop,
                force: true,
            },
            None,
            "forced",
        )
        .await;

    assert_eq!(preview.blockers.len(), 2, "{:?}", preview.blockers);
    assert!(matches!(refused, Err(StorageError::MoveBlocked(_))));
    assert_eq!(store.get_repository(web).await.unwrap().project_id, app);
}
