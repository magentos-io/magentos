//! Integration tests for what a task asks for: its description and priority,
//! editing them, and the history of its changes.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, OrganizationId, ProjectOwner,
    RepositoryId, TASK_LIST_DESCRIPTION_LENGTH, TaskId, UpdateTaskRequest,
};
use magentos_storage::{StorageError, Store, TaskListFilter};
use sqlx::PgPool;
use uuid::Uuid;

async fn repository(pool: &PgPool) -> (Store, RepositoryId) {
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'org')")
        .bind(Uuid::nil())
        .execute(pool)
        .await
        .unwrap();
    let store = Store::new(pool.clone());
    let project = store
        .create_project(
            CreateProjectRequest {
                name: "p".to_owned(),
                owner: ProjectOwner::Organization(OrganizationId(Uuid::nil())),
            },
            "project",
        )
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
            "repository",
        )
        .await
        .unwrap();
    (store, repository.id)
}

fn create(
    repository_id: RepositoryId,
    description: Option<&str>,
    priority: Option<i32>,
) -> CreateTaskRequest {
    CreateTaskRequest {
        parent_task_id: None,
        kind: None,
        assigned_agent_id: None,
        repository_id,
        title: "Fix the login".to_owned(),
        base_sha: "a".repeat(40),
        description: description.map(str::to_owned),
        priority,
        external_link: None,
        environment: None,
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_keeps_its_description_and_priority(pool: PgPool) {
    let (store, repository_id) = repository(&pool).await;

    let task = store
        .create_task(
            create(repository_id, Some("The form loses the password."), Some(7)),
            "create",
        )
        .await
        .unwrap();
    assert_eq!(task.description, "The form loses the password.");
    assert_eq!(task.priority, 7);
    let detail = store.get_task(task.id, None).await.unwrap();
    assert_eq!(detail.task.description, "The form loses the password.");
    assert_eq!(detail.task.priority, 7);
    assert!(detail.history.is_empty());

    let bare = store
        .create_task(create(repository_id, None, None), "bare")
        .await
        .unwrap();
    assert_eq!((bare.description.as_str(), bare.priority), ("", 0));

    let error = store
        .create_task(create(repository_id, None, Some(101)), "too-urgent")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidRequest(_)));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_update_is_validated_replayed_and_recorded(pool: PgPool) {
    let (store, repository_id) = repository(&pool).await;
    let task = store
        .create_task(create(repository_id, Some("old"), None), "create")
        .await
        .unwrap();

    for invalid in [
        UpdateTaskRequest::default(),
        UpdateTaskRequest {
            priority: Some(-101),
            ..UpdateTaskRequest::default()
        },
        UpdateTaskRequest {
            title: Some("  ".to_owned()),
            ..UpdateTaskRequest::default()
        },
    ] {
        let error = store
            .update_task(task.id, invalid, None, "invalid")
            .await
            .unwrap_err();
        assert!(matches!(error, StorageError::InvalidRequest(_)));
    }

    let update = || UpdateTaskRequest {
        description: Some("new".to_owned()),
        priority: Some(-3),
        ..UpdateTaskRequest::default()
    };
    let first = store
        .update_task(task.id, update(), None, "update")
        .await
        .unwrap();
    let replay = store
        .update_task(task.id, update(), None, "update")
        .await
        .unwrap();
    assert_eq!((first.description.as_str(), first.priority), ("new", -3));
    assert_eq!(
        first.title, "Fix the login",
        "an absent field stays as it is"
    );
    assert_eq!(first.version, task.version + 1);
    assert_eq!(replay.version, first.version);

    let other = UpdateTaskRequest {
        priority: Some(4),
        ..UpdateTaskRequest::default()
    };
    let error = store
        .update_task(task.id, other, None, "update")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::IdempotencyKeyReused));
    let error = store
        .update_task(TaskId(Uuid::new_v4()), update(), None, "elsewhere")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::TaskNotFound));

    let changes: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT before_state->>'description', after_state->>'description'
         FROM change_log WHERE table_name = 'tasks' AND change_kind = 'update'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        changes,
        vec![(Some("old".to_owned()), Some("new".to_owned()))],
        "the replay wrote no second row"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_history_says_why_each_change_stopped(pool: PgPool) {
    let (store, repository_id) = repository(&pool).await;
    let task = store
        .create_task(create(repository_id, None, None), "create")
        .await
        .unwrap();
    let change = |epoch: i64, sha: char, status: &'static str, at: &'static str| {
        let pool = pool.clone();
        async move {
            let id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO changes (id, task_id, proposed_by, lease_epoch, agent_model,
                                      base_sha, result_sha, branch, status, created_at)
                 VALUES ($1, $2, $3, $4, 'qwen3-coder-30b', $5, $6, $7, $8, $9::timestamptz)",
            )
            .bind(id)
            .bind(task.id.0)
            .bind(Uuid::new_v4())
            .bind(epoch)
            .bind("a".repeat(40))
            .bind(sha.to_string().repeat(40))
            .bind(format!("magentos/t-e{epoch}"))
            .bind(status)
            .bind(at)
            .execute(&pool)
            .await
            .unwrap();
            id
        }
    };
    let rejected = change(1, 'b', "rejected", "2026-11-16T10:00:00Z").await;
    let stale = change(2, 'c', "stale", "2026-11-16T11:00:00Z").await;
    let open = change(3, 'd', "proposed", "2026-11-16T12:00:00Z").await;

    // The first change: a red check, a passing one, and the operator's verdict.
    sqlx::query(
        "INSERT INTO change_checks (change_id, task_id, name, commit_sha, status, conclusion)
         VALUES ($1, $2, 'test', $3, 'completed', 'failure'),
                ($1, $2, 'lint', $3, 'completed', 'success'),
                ($1, $2, 'build', $3, 'in_progress', NULL)",
    )
    .bind(rejected)
    .bind(task.id.0)
    .bind("b".repeat(40))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO change_reviews (id, change_id, task_id, verdict, note)
         VALUES ($1, $3, $4, 'approved', 'looks fine'),
                ($2, $3, $4, 'rejected', 'keeps the old API')",
    )
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .bind(rejected)
    .bind(task.id.0)
    .execute(&pool)
    .await
    .unwrap();
    // The second: the worker's outcome.
    sqlx::query(
        "INSERT INTO change_integrations
            (change_id, task_id, pull_request_number, pull_request_url, target_branch, outcome)
         VALUES ($1, $2, 7, 'https://example.com/pr/7', 'main', 'main moved past the base')",
    )
    .bind(stale)
    .bind(task.id.0)
    .execute(&pool)
    .await
    .unwrap();

    let history = store.get_task(task.id, None).await.unwrap().history;

    let ids: Vec<Uuid> = history.iter().map(|attempt| attempt.change_id.0).collect();
    assert_eq!(ids, [rejected, stale, open], "oldest first");
    let [first, second, third] = &history[..] else {
        unreachable!()
    };
    assert_eq!(first.status, "rejected");
    assert_eq!(first.agent_model.as_deref(), Some("qwen3-coder-30b"));
    assert_eq!(
        first.failed_checks.len(),
        1,
        "passing and running checks are left out"
    );
    assert_eq!(
        (
            first.failed_checks[0].name.as_str(),
            first.failed_checks[0].conclusion.as_str()
        ),
        ("test", "failure")
    );
    assert_eq!(first.rejection_notes, ["keeps the old API"]);
    assert_eq!(first.outcome, None);
    assert_eq!(second.outcome.as_deref(), Some("main moved past the base"));
    assert!(second.failed_checks.is_empty() && second.rejection_notes.is_empty());
    assert_eq!((third.lease_epoch, third.status.as_str()), (3, "proposed"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_list_carries_an_excerpt_and_a_read_the_whole_description(pool: PgPool) {
    let (store, repository_id) = repository(&pool).await;
    let long = "é".repeat(TASK_LIST_DESCRIPTION_LENGTH + 20);
    let short = "x".repeat(TASK_LIST_DESCRIPTION_LENGTH);
    let long_task = store
        .create_task(create(repository_id, Some(&long), None), "long")
        .await
        .unwrap();
    store
        .create_task(create(repository_id, Some(&short), None), "short")
        .await
        .unwrap();

    let page = store
        .list_tasks(None, &TaskListFilter::default())
        .await
        .unwrap();
    let excerpts: Vec<&str> = page
        .tasks
        .iter()
        .map(|item| item.task.description.as_str())
        .collect();
    assert_eq!(excerpts[0].chars().count(), TASK_LIST_DESCRIPTION_LENGTH);
    assert!(excerpts[0].ends_with('…'));
    assert_eq!(excerpts[1], short, "a description that fits is not cut");
    let detail = store.get_task(long_task.id, None).await.unwrap();
    assert_eq!(detail.task.description, long);
}
