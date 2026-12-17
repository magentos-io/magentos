//! Integration tests for resource tags against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    AgentId, OrganizationId, ProjectId, RepositoryId, TagKey, TagSelector, TagTarget, TaskId,
    UserId,
};
use magentos_storage::{StorageError, Store, TaskListFilter};
use sqlx::PgPool;
use uuid::Uuid;

struct Fixture {
    organization: OrganizationId,
    project: ProjectId,
    repository: RepositoryId,
    task: TaskId,
}

async fn fixture(pool: &PgPool) -> Fixture {
    let (organization, project, repository, task) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'org')")
        .bind(organization)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, name, organization_id) VALUES ($1, 'project', $2)")
        .bind(project)
        .bind(organization)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO repositories (id, project_id, name, git_remote_url)
         VALUES ($1, $2, 'repository', 'https://example.com/repository.git')",
    )
    .bind(repository)
    .bind(project)
    .execute(pool)
    .await
    .unwrap();
    insert_task(pool, task, repository).await;
    Fixture {
        organization: OrganizationId(organization),
        project: ProjectId(project),
        repository: RepositoryId(repository),
        task: TaskId(task),
    }
}

async fn insert_task(pool: &PgPool, id: Uuid, repository: Uuid) {
    sqlx::query(
        "INSERT INTO tasks (id, repository_id, title, base_sha, status)
         VALUES ($1, $2, 'task', $3, 'ready')",
    )
    .bind(id)
    .bind(repository)
    .bind("a".repeat(40))
    .execute(pool)
    .await
    .unwrap();
}

fn key(value: &str) -> TagKey {
    TagKey::new(value).unwrap()
}

async fn tag(store: &Store, target: TagTarget, name: &str, value: &str) {
    store
        .set_tag(
            target,
            key(name),
            value.to_owned(),
            None,
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn setting_a_key_again_replaces_its_value(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    let target = TagTarget::Task(fixture.task);

    tag(&store, target, "team", "payments").await;
    tag(&store, target, "team", "billing").await;
    tag(&store, target, "area", "").await;

    let tags = store.list_tags(target).await.unwrap();
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0].key.as_str(), "area");
    assert_eq!(tags[0].value, "");
    assert_eq!(tags[1].key.as_str(), "team");
    assert_eq!(tags[1].value, "billing");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn each_resource_kind_has_its_own_tags(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    let agent = insert_agent(&pool, fixture.project).await;
    let targets = [
        TagTarget::Project(fixture.project),
        TagTarget::Repository(fixture.repository),
        TagTarget::Task(fixture.task),
        TagTarget::Agent(AgentId(agent)),
    ];

    for (index, target) in targets.into_iter().enumerate() {
        tag(&store, target, "team", &index.to_string()).await;
    }

    for (index, target) in targets.into_iter().enumerate() {
        let tags = store.list_tags(target).await.unwrap();
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].value, index.to_string());
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn missing_targets_report_their_own_kind(pool: PgPool) {
    let store = Store::new(pool);
    let id = Uuid::new_v4();

    let project = store
        .set_tag(
            TagTarget::Project(ProjectId(id)),
            key("team"),
            String::new(),
            None,
            "project",
        )
        .await;
    let repository = store
        .list_tags(TagTarget::Repository(RepositoryId(id)))
        .await;
    let task = store
        .remove_tag(TagTarget::Task(TaskId(id)), key("team"), None, "task")
        .await;
    let agent = store.list_tags(TagTarget::Agent(AgentId(id))).await;

    assert!(matches!(project, Err(StorageError::ProjectNotFound)));
    assert!(matches!(repository, Err(StorageError::RepositoryNotFound)));
    assert!(matches!(task, Err(StorageError::TaskNotFound)));
    assert!(matches!(agent, Err(StorageError::AgentNotFound)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn removal_replays_and_reports_missing_tags(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    let target = TagTarget::Task(fixture.task);
    tag(&store, target, "team", "payments").await;

    let removed = store
        .remove_tag(target, key("team"), None, "remove")
        .await
        .unwrap();
    let replay = store
        .remove_tag(target, key("team"), None, "remove")
        .await
        .unwrap();
    let missing = store
        .remove_tag(target, key("team"), None, "remove-again")
        .await;

    assert_eq!(removed.value, "payments");
    assert_eq!(replay.value, "payments");
    assert!(matches!(missing, Err(StorageError::TagNotFound)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn key_reuse_with_another_value_is_rejected(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    let target = TagTarget::Task(fixture.task);

    store
        .set_tag(target, key("team"), "a".to_owned(), None, "key")
        .await
        .unwrap();
    let reused = store
        .set_tag(target, key("team"), "b".to_owned(), None, "key")
        .await;

    assert!(matches!(reused, Err(StorageError::IdempotencyKeyReused)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn lists_filter_by_key_or_exact_value(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    let other_task = Uuid::new_v4();
    insert_task(&pool, other_task, fixture.repository.0).await;
    tag(&store, TagTarget::Task(fixture.task), "team", "payments").await;
    tag(
        &store,
        TagTarget::Task(TaskId(other_task)),
        "team",
        "billing",
    )
    .await;
    tag(
        &store,
        TagTarget::Project(fixture.project),
        "team",
        "payments",
    )
    .await;
    tag(
        &store,
        TagTarget::Repository(fixture.repository),
        "team",
        "payments",
    )
    .await;

    let by_key = TagSelector::parse("team").unwrap();
    let by_value = TagSelector::parse("team=payments").unwrap();
    let absent = TagSelector::parse("team=nobody").unwrap();

    let tasks = |selector: &TagSelector| {
        let filter = TaskListFilter {
            tag: Some(selector.clone()),
            ..TaskListFilter::default()
        };
        let store = store.clone();
        async move { store.list_tasks(None, &filter).await.unwrap().tasks }
    };
    assert_eq!(tasks(&by_key).await.len(), 2);
    let exact = tasks(&by_value).await;
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].task.id, fixture.task);
    assert!(tasks(&absent).await.is_empty());

    assert_eq!(
        store
            .list_projects(None, None, Some(&by_value), None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        store
            .list_projects(None, None, Some(&absent), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .list_repositories(None, Some(&by_value), None)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        store
            .list_repositories(None, Some(&absent), None)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn tags_never_block_deletion_and_leave_nothing_behind(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    tag(&store, TagTarget::Task(fixture.task), "team", "a").await;
    store
        .delete_task(fixture.task, false, "delete-task")
        .await
        .unwrap();

    tag(&store, TagTarget::Project(fixture.project), "team", "a").await;
    tag(
        &store,
        TagTarget::Repository(fixture.repository),
        "team",
        "a",
    )
    .await;
    store
        .delete_organization(fixture.organization, true, "delete-organization")
        .await
        .unwrap();

    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM resource_tags")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(remaining, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn tagging_leaves_the_task_version_alone(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;

    tag(&store, TagTarget::Task(fixture.task), "team", "a").await;

    let version: i64 = sqlx::query_scalar("SELECT version FROM tasks WHERE id=$1")
        .bind(fixture.task.0)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(version, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_acting_user_is_recorded_on_tag_events(pool: PgPool) {
    let store = Store::new(pool.clone());
    let fixture = fixture(&pool).await;
    let actor = UserId(Uuid::new_v4());

    store
        .set_tag(
            TagTarget::Task(fixture.task),
            key("team"),
            "a".to_owned(),
            Some(actor),
            "key",
        )
        .await
        .unwrap();

    let payload: serde_json::Value = sqlx::query_scalar(
        "SELECT payload FROM events
         WHERE aggregate_type='task' AND aggregate_id=$1 AND event_type='io.magentos.tag.set.v1'",
    )
    .bind(fixture.task.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(payload["actor"], actor.0.to_string());
    assert_eq!(payload["key"], "team");
}

async fn insert_agent(pool: &PgPool, project: ProjectId) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO agents (id, project_id, name) VALUES ($1, $2, 'agent')")
        .bind(id)
        .bind(project.0)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn insert_agent_tag(pool: &PgPool, agent: Uuid, key: &str) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO resource_tags (id, agent_id, key) VALUES ($1, $2, $3)")
        .bind(Uuid::new_v4())
        .bind(agent)
        .bind(key)
        .execute(pool)
        .await
        .map(drop)
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_schema_gives_an_agent_tag_one_target_and_one_key(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let agent = insert_agent(&pool, fixture.project).await;

    insert_agent_tag(&pool, agent, "requires.lang")
        .await
        .unwrap();
    assert!(
        insert_agent_tag(&pool, agent, "requires.lang")
            .await
            .is_err(),
        "a key is unique on its agent"
    );
    let both = sqlx::query(
        "INSERT INTO resource_tags (id, agent_id, task_id, key) VALUES ($1, $2, $3, 'team')",
    )
    .bind(Uuid::new_v4())
    .bind(agent)
    .bind(fixture.task.0)
    .execute(&pool)
    .await;
    assert!(both.is_err(), "a tag has exactly one target");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_tag_change_is_filed_under_its_agent(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let agent = insert_agent(&pool, fixture.project).await;

    insert_agent_tag(&pool, agent, "requires.lang")
        .await
        .unwrap();

    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log
         WHERE table_name = 'resource_tags' AND $1 = ANY(resources)",
    )
    .bind(agent)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(logged, 1);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn former_requirement_tags_become_labels(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let agent = insert_agent(&pool, fixture.project).await;
    insert_agent_tag(&pool, agent, "requires.lang")
        .await
        .unwrap();
    insert_agent_tag(&pool, agent, "requires.gpu")
        .await
        .unwrap();
    insert_agent_tag(&pool, agent, "io.magentos.agent.label.gpu")
        .await
        .unwrap();
    let long = format!("requires.{}", "x".repeat(50));
    for key in ["requires.lang", long.as_str(), "team"] {
        sqlx::query("INSERT INTO resource_tags (id, task_id, key, value) VALUES ($1, $2, $3, 'v')")
            .bind(Uuid::new_v4())
            .bind(fixture.task.0)
            .bind(key)
            .execute(&pool)
            .await
            .unwrap();
    }

    sqlx::raw_sql(include_str!(
        "../../../../../migrations/0030_typed_capabilities.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();

    let keys = |column: &'static str, id: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(&format!(
                "SELECT key FROM resource_tags WHERE {column} = $1 ORDER BY key"
            ))
            .bind(id)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(
        keys("agent_id", agent).await,
        [
            "io.magentos.agent.label.gpu",
            "io.magentos.agent.label.lang",
            "requires.gpu"
        ],
        "a key the agent already carries is left as it is"
    );
    assert_eq!(
        keys("task_id", fixture.task.0).await,
        [
            "io.magentos.task.requires.label.lang",
            long.as_str(),
            "team"
        ],
        "a key too long to rewrite is left as it is"
    );
}
