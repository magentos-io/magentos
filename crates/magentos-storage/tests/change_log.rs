//! Integration tests for the change log against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.
#![allow(
    clippy::disallowed_methods,
    reason = "raw transactions stand in for manual SQL sessions the log must still record"
)]

use magentos_contracts::{
    ActorKind, AgentId, AgentPrincipal, ChangeKind, ChangeLogCommit, ChangeLogEntry,
    ChangeLogEntryId, ChangeLogPosition, ChangeLogQuery, ChangeLogStreamQuery,
    ConnectionAuthMethod, ConnectionOwner, ConnectionProvider, CreateConnectionRequest,
    CreateOrganizationRequest, CreateUserRequest, OrganizationId, Principal, ProjectId, TagKey,
    TagTarget, TaskId,
};
use magentos_storage::{ChangeContext, SecretCipher, StorageError, Store, with_change_context};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

/// Base64 of 32 zero bytes: a throwaway root key for tests only.
const TEST_ROOT_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// Tables that are bookkeeping rather than state, plus the log itself.
const UNLOGGED_TABLES: [&str; 6] = [
    "_sqlx_migrations",
    "change_log",
    "change_log_commits",
    "events",
    "idempotency_keys",
    "outbox",
];

struct Fixture {
    organization: Uuid,
    project: Uuid,
    repository: Uuid,
    task: Uuid,
}

async fn fixture(pool: &PgPool) -> Fixture {
    let fixture = Fixture {
        organization: Uuid::new_v4(),
        project: Uuid::new_v4(),
        repository: Uuid::new_v4(),
        task: Uuid::new_v4(),
    };
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'org')")
        .bind(fixture.organization)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO projects (id, name, organization_id) VALUES ($1, 'project', $2)")
        .bind(fixture.project)
        .bind(fixture.organization)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO repositories (id, project_id, name, git_remote_url)
         VALUES ($1, $2, 'repository', 'https://example.com/repository.git')",
    )
    .bind(fixture.repository)
    .bind(fixture.project)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tasks (id, repository_id, title, base_sha, status)
         VALUES ($1, $2, 'task', $3, 'ready')",
    )
    .bind(fixture.task)
    .bind(fixture.repository)
    .bind("0".repeat(40))
    .execute(pool)
    .await
    .unwrap();
    fixture
}

fn store(pool: &PgPool) -> Store {
    let cipher = SecretCipher::from_base64(TEST_ROOT_KEY, "test".to_owned()).unwrap();
    Store::with_secret_cipher(pool.clone(), cipher)
}

fn key(name: &str) -> TagKey {
    TagKey::new(name.to_owned()).unwrap()
}

async fn history(store: &Store, resource: Uuid) -> Vec<ChangeLogEntry> {
    store
        .list_resource_changes(resource, &ChangeLogQuery::default())
        .await
        .unwrap()
        .entries
}

async fn count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM change_log")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_state_table_records_its_changes(pool: PgPool) {
    let uncovered: Vec<String> = sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables
         WHERE schemaname = 'public'
           AND tablename <> ALL($1)
           AND NOT EXISTS (
               SELECT 1 FROM pg_trigger t
               JOIN pg_proc p ON p.oid = t.tgfoid
               WHERE t.tgrelid = format('%I', tablename)::regclass
                 AND p.proname = 'record_change'
                 AND t.tgenabled <> 'D'
           )
         ORDER BY 1",
    )
    .bind(UNLOGGED_TABLES.map(str::to_owned).to_vec())
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(uncovered, Vec::<String>::new());
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_update_keeps_both_states_and_its_delta(pool: PgPool) {
    let fixture = fixture(&pool).await;
    sqlx::query("UPDATE tasks SET status='blocked', version=version+1 WHERE id=$1")
        .bind(fixture.task)
        .execute(&pool)
        .await
        .unwrap();

    let entries = history(&store(&pool), fixture.task).await;

    assert_eq!(entries.len(), 2);
    let update = &entries[0];
    assert_eq!(update.change, ChangeKind::Update);
    assert_eq!(update.table, "tasks");
    assert_eq!(update.record_key, fixture.task.to_string());
    assert_eq!(update.before.as_ref().unwrap()["status"], "ready");
    assert_eq!(update.after.as_ref().unwrap()["status"], "blocked");
    assert_eq!(update.delta.len(), 2);
    assert_eq!(update.delta["status"].before, "ready");
    assert_eq!(update.delta["status"].after, "blocked");
    assert_eq!(update.delta["version"].after, 2);

    let insert = &entries[1];
    assert_eq!(insert.change, ChangeKind::Insert);
    assert!(insert.before.is_none());
    assert_eq!(insert.delta["title"].after, "task");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_update_that_changes_nothing_is_not_recorded(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let before = count(&pool).await;

    sqlx::query("UPDATE tasks SET title=title WHERE id=$1")
        .bind(fixture.task)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(count(&pool).await, before);
}

#[sqlx::test(migrations = "../../migrations")]
async fn child_rows_are_filed_under_their_parent(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let store = store(&pool);

    store
        .set_tag(
            TagTarget::Task(TaskId(fixture.task)),
            key("team"),
            "payments".to_owned(),
            None,
            "tag",
        )
        .await
        .unwrap();

    let entries = history(&store, fixture.task).await;
    assert_eq!(entries[0].table, "resource_tags");
    assert_eq!(entries[0].delta["value"].after, "payments");
    assert_eq!(entries[0].operation.as_deref(), Some("tags.set"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_detached_reference_stays_in_the_old_parents_history(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let connection = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO connections
            (id, organization_id, provider, auth_method, name, status)
         VALUES ($1, $2, 'generic_git', 'public', 'git', 'active')",
    )
    .bind(connection)
    .bind(fixture.organization)
    .execute(&pool)
    .await
    .unwrap();
    for value in [Some(connection), None] {
        sqlx::query("UPDATE repositories SET connection_id=$1 WHERE id=$2")
            .bind(value)
            .bind(fixture.repository)
            .execute(&pool)
            .await
            .unwrap();
    }

    let entries = history(&store(&pool), connection).await;

    assert_eq!(entries[0].table, "repositories");
    assert_eq!(
        entries[0].delta["connection_id"].before,
        connection.to_string()
    );
    assert!(entries[0].delta["connection_id"].after.is_null());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_forced_delete_records_every_cascaded_row_and_survives_it(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let store = store(&pool);
    store
        .set_tag(
            TagTarget::Task(TaskId(fixture.task)),
            key("team"),
            String::new(),
            None,
            "tag",
        )
        .await
        .unwrap();

    store
        .delete_organization(OrganizationId(fixture.organization), true, "delete")
        .await
        .unwrap();

    let query = ChangeLogQuery {
        operation: Some("organizations.delete".to_owned()),
        change: Some(ChangeKind::Delete),
        ..ChangeLogQuery::default()
    };
    let deleted = store.list_changes(&query).await.unwrap().entries;
    let mut tables: Vec<&str> = deleted.iter().map(|entry| entry.table.as_str()).collect();
    tables.sort_unstable();
    assert_eq!(
        tables,
        [
            "organizations",
            "projects",
            "repositories",
            "resource_tags",
            "tasks"
        ]
    );
    assert!(
        deleted
            .iter()
            .all(|entry| entry.transaction_id == deleted[0].transaction_id)
    );

    let entries = history(&store, fixture.task).await;
    let task_delete = entries
        .iter()
        .find(|entry| entry.table == "tasks" && entry.change == ChangeKind::Delete)
        .unwrap();
    assert_eq!(task_delete.before.as_ref().unwrap()["title"], "task");
    assert!(task_delete.after.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_command_leaves_nothing_in_the_log(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let before = count(&pool).await;

    let result = store(&pool)
        .delete_project(ProjectId(fixture.project), false, "delete")
        .await;

    assert!(matches!(result, Err(StorageError::ResourceHasDependents)));
    assert_eq!(count(&pool).await, before);
}

#[sqlx::test(migrations = "../../migrations")]
async fn replaying_a_command_records_it_once(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let store = store(&pool);
    let target = TagTarget::Task(TaskId(fixture.task));

    for _ in 0..2 {
        store
            .set_tag(target, key("team"), "a".to_owned(), None, "same-key")
            .await
            .unwrap();
    }

    let query = ChangeLogQuery {
        table: Some("resource_tags".to_owned()),
        ..ChangeLogQuery::default()
    };
    assert_eq!(store.list_changes(&query).await.unwrap().entries.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_log_cannot_be_rewritten(pool: PgPool) {
    fixture(&pool).await;

    for statement in [
        "UPDATE change_log SET actor=NULL",
        "DELETE FROM change_log",
        "TRUNCATE change_log",
        "UPDATE change_log_commits SET committed_at=now()",
        "DELETE FROM change_log_commits",
        "TRUNCATE change_log_commits",
    ] {
        let error = sqlx::query(statement).execute(&pool).await.unwrap_err();
        assert!(error.to_string().contains("append-only"), "{statement}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn secret_material_never_reaches_the_log(pool: PgPool) {
    let store = store(&pool);
    let owner = store
        .create_user(
            CreateUserRequest {
                name: "owner".to_owned(),
            },
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
    let credential = "super-secret-token";
    store
        .create_connection(
            CreateConnectionRequest {
                owner: ConnectionOwner::User(owner.id),
                provider: ConnectionProvider::new("github".to_owned()).unwrap(),
                auth_method: ConnectionAuthMethod::PersonalAccessToken,
                name: "github".to_owned(),
                provider_config: json!({}),
                credential: Some(credential.to_owned()),
            },
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();

    let (ciphertext, nonce): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT ciphertext, nonce FROM encrypted_secrets")
            .fetch_one(&pool)
            .await
            .unwrap();
    let entries = store
        .list_changes(&ChangeLogQuery {
            table: Some("encrypted_secrets".to_owned()),
            ..ChangeLogQuery::default()
        })
        .await
        .unwrap()
        .entries;
    assert_eq!(entries.len(), 1);
    let state = entries[0].after.as_ref().unwrap().as_object().unwrap();
    for hidden in ["ciphertext", "nonce", "wrapped_key", "wrapping_nonce"] {
        assert!(!state.contains_key(hidden), "{hidden}");
    }
    assert_eq!(state["algorithm"], "aes-256-gcm");

    let everything: String =
        sqlx::query_scalar("SELECT json_agg(change_log)::text FROM change_log")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!everything.contains(credential));
    assert!(!everything.contains(&hex(&ciphertext)));
    assert!(!everything.contains(&hex(&nonce)));
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_change_context_attributes_commands_and_plain_writes(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let store = store(&pool);
    let actor = AgentId(Uuid::new_v4());
    let context = ChangeContext {
        principal: Some(Principal::Agent(AgentPrincipal {
            agent_id: actor,
            project_id: ProjectId(fixture.project),
        })),
        request_id: Some("request-1".to_owned()),
    };

    let organization = with_change_context(context, async {
        store
            .delete_task(TaskId(fixture.task), false, "delete")
            .await
            .unwrap();
        store
            .create_organization(
                CreateOrganizationRequest {
                    name: "other".to_owned(),
                },
                &Uuid::new_v4().to_string(),
            )
            .await
            .unwrap()
    })
    .await;

    let query = ChangeLogQuery {
        actor: Some(actor.0),
        actor_kind: Some(ActorKind::Agent),
        request_id: Some("request-1".to_owned()),
        ..ChangeLogQuery::default()
    };
    let entries = store.list_changes(&query).await.unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|entry| entry.actor_kind == Some(ActorKind::Agent))
    );
    assert_eq!(
        entries[0].operation.as_deref(),
        Some("organizations.create")
    );
    assert_eq!(entries[0].resources, [organization.id.0]);
    assert_eq!(entries[1].operation.as_deref(), Some("tasks.delete"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn manual_sql_is_recorded_without_attribution(pool: PgPool) {
    let fixture = fixture(&pool).await;

    let entries = history(&store(&pool), fixture.organization).await;

    let insert = entries.last().unwrap();
    assert_eq!(insert.table, "organizations");
    assert!(insert.actor.is_none());
    assert!(insert.actor_kind.is_none());
    assert!(insert.request_id.is_none());
    assert!(insert.operation.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn context_does_not_leak_to_the_next_user_of_a_connection(pool: PgPool) {
    let pool_of_one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let store = store(&pool_of_one);
    let context = ChangeContext {
        principal: Some(Principal::Operator),
        request_id: Some("request-1".to_owned()),
    };
    with_change_context(
        context,
        store.create_organization(
            CreateOrganizationRequest {
                name: "first".to_owned(),
            },
            &Uuid::new_v4().to_string(),
        ),
    )
    .await
    .unwrap();

    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'second')")
        .bind(Uuid::new_v4())
        .execute(&pool_of_one)
        .await
        .unwrap();

    let entries = store
        .list_changes(&ChangeLogQuery::default())
        .await
        .unwrap()
        .entries;
    assert_eq!(entries[0].after.as_ref().unwrap()["name"], "second");
    assert!(entries[0].actor.is_none());
    assert!(entries[0].actor_kind.is_none());
    assert!(entries[0].request_id.is_none());
    assert!(entries[0].operation.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn pages_walk_the_log_newest_first_without_gaps(pool: PgPool) {
    let store = store(&pool);
    for index in 0..5 {
        store
            .create_user(
                CreateUserRequest {
                    name: format!("user-{index}"),
                },
                &Uuid::new_v4().to_string(),
            )
            .await
            .unwrap();
    }

    let mut query = ChangeLogQuery {
        limit: Some(2),
        ..ChangeLogQuery::default()
    };
    let mut seen = Vec::new();
    let mut pages = 0;
    loop {
        let page = store.list_changes(&query).await.unwrap();
        pages += 1;
        seen.extend(page.entries.iter().map(|entry| entry.id.0));
        match page.next_before {
            Some(cursor) => query.before = Some(cursor),
            None => break,
        }
    }

    assert_eq!(pages, 3);
    assert_eq!(seen.len(), 5);
    assert!(seen.windows(2).all(|pair| pair[0] > pair[1]));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_time_window_bounds_the_log(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let store = store(&pool);
    let entries = history(&store, fixture.task).await;
    let at = entries[0].occurred_at;

    let until = ChangeLogQuery {
        until: Some(at),
        table: Some("tasks".to_owned()),
        ..ChangeLogQuery::default()
    };
    let since = ChangeLogQuery {
        since: Some(at),
        table: Some("tasks".to_owned()),
        ..ChangeLogQuery::default()
    };

    assert!(store.list_changes(&until).await.unwrap().entries.is_empty());
    assert_eq!(store.list_changes(&since).await.unwrap().entries.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_missing_entry_is_not_found(pool: PgPool) {
    assert!(matches!(
        store(&pool).get_change(ChangeLogEntryId(i64::MAX)).await,
        Err(StorageError::ChangeLogEntryNotFound)
    ));
}

async fn insert_organization<'c>(executor: impl sqlx::PgExecutor<'c>, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
        .bind(id)
        .bind(name)
        .execute(executor)
        .await
        .unwrap();
    id
}

/// Every commit after `after`, read in batches as a stream reader would.
async fn commits_after(
    store: &Store,
    mut after: ChangeLogPosition,
    query: &ChangeLogStreamQuery,
) -> Vec<ChangeLogCommit> {
    let mut commits = Vec::new();
    loop {
        let batch = store.read_commits(after, query, 2).await.unwrap();
        commits.extend(batch.commits);
        match batch.scanned_to {
            Some(position) => after = position,
            None => return commits,
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn commits_stream_in_commit_order_not_insert_order(pool: PgPool) {
    let store = store(&pool);
    let start = store.change_log_head().await.unwrap();

    let mut first = pool.begin().await.unwrap();
    let early = insert_organization(&mut *first, "inserted-first").await;
    let mut second = pool.begin().await.unwrap();
    let late = insert_organization(&mut *second, "committed-first").await;
    second.commit().await.unwrap();

    let batch = store
        .read_commits(start, &ChangeLogStreamQuery::default(), 100)
        .await
        .unwrap();
    assert_eq!(batch.commits.len(), 1);
    assert_eq!(batch.commits[0].entries[0].record_key, late.to_string());
    let cursor = batch.scanned_to.unwrap();

    first.commit().await.unwrap();

    // A reader that already moved past the second commit still gets the first.
    let batch = store
        .read_commits(cursor, &ChangeLogStreamQuery::default(), 100)
        .await
        .unwrap();
    assert_eq!(batch.commits.len(), 1);
    let resumed = &batch.commits[0];
    assert_eq!(resumed.entries[0].record_key, early.to_string());
    assert!(resumed.position > cursor);
    assert!(resumed.entries[0].id.0 < history(&store, late).await[0].id.0);
    assert_eq!(store.change_log_head().await.unwrap(), resumed.position);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_transaction_is_one_commit_with_its_entries_in_order(pool: PgPool) {
    let store = store(&pool);
    let start = store.change_log_head().await.unwrap();

    let mut transaction = pool.begin().await.unwrap();
    for name in ["a", "b", "c"] {
        insert_organization(&mut *transaction, name).await;
    }
    transaction.commit().await.unwrap();

    let commits = commits_after(&store, start, &ChangeLogStreamQuery::default()).await;
    assert_eq!(commits.len(), 1);
    let commit = &commits[0];
    assert_eq!(commit.entries.len(), 3);
    assert!(
        commit
            .entries
            .windows(2)
            .all(|pair| pair[0].id.0 < pair[1].id.0)
    );
    assert!(
        commit
            .entries
            .iter()
            .all(|entry| entry.transaction_id == commit.transaction_id)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_rolled_back_transaction_takes_no_position(pool: PgPool) {
    let store = store(&pool);
    let start = store.change_log_head().await.unwrap();

    let mut transaction = pool.begin().await.unwrap();
    insert_organization(&mut *transaction, "abandoned").await;
    transaction.rollback().await.unwrap();

    assert_eq!(store.change_log_head().await.unwrap(), start);
    let batch = store
        .read_commits(start, &ChangeLogStreamQuery::default(), 100)
        .await
        .unwrap();
    assert!(batch.commits.is_empty());
    assert_eq!(batch.scanned_to, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn stream_filters_skip_commits_without_moving_the_cursor_back(pool: PgPool) {
    let fixture = fixture(&pool).await;
    let store = store(&pool);
    let head = store.change_log_head().await.unwrap();

    // The repository's insert and the task's (which references it).
    let by_resource = ChangeLogStreamQuery {
        resource: Some(fixture.repository),
        ..ChangeLogStreamQuery::default()
    };
    let commits = commits_after(&store, ChangeLogPosition::START, &by_resource).await;
    let tables: Vec<&str> = commits
        .iter()
        .flat_map(|commit| &commit.entries)
        .map(|entry| entry.table.as_str())
        .collect();
    assert_eq!(tables, ["repositories", "tasks"]);

    let by_table = ChangeLogStreamQuery {
        table: Some("tasks".to_owned()),
        ..ChangeLogStreamQuery::default()
    };
    let commits = commits_after(&store, ChangeLogPosition::START, &by_table).await;
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].entries[0].record_key, fixture.task.to_string());

    // Nothing matches, yet the reader still learns how far it has read.
    let nothing = ChangeLogStreamQuery {
        table: Some("groups".to_owned()),
        ..ChangeLogStreamQuery::default()
    };
    let batch = store
        .read_commits(ChangeLogPosition::START, &nothing, 100)
        .await
        .unwrap();
    assert!(batch.commits.is_empty());
    assert_eq!(batch.scanned_to, Some(head));
}

#[sqlx::test(migrations = "../../migrations")]
async fn listeners_hear_of_commits_once_they_are_visible(pool: PgPool) {
    let store = store(&pool);
    let mut listener = store.listen_for_commits().await.unwrap();

    let mut pending = pool.begin().await.unwrap();
    insert_organization(&mut *pending, "pending").await;
    let committed = insert_organization(&pool, "committed").await;

    // Only the committed transaction is announced, and it is readable.
    let position = listener.next().await.unwrap().unwrap();
    assert_eq!(store.change_log_head().await.unwrap(), position);
    let batch = store
        .read_commits(
            ChangeLogPosition(position.0 - 1),
            &ChangeLogStreamQuery::default(),
            1,
        )
        .await
        .unwrap();
    assert_eq!(
        batch.commits[0].entries[0].record_key,
        committed.to_string()
    );

    pending.commit().await.unwrap();
    let next = listener.next().await.unwrap().unwrap();
    assert!(next > position);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_listener_stops_when_its_store_closes(pool: PgPool) {
    let store = store(&pool);
    let mut listener = store.listen_for_commits().await.unwrap();

    pool.close().await;

    assert!(store.is_closed());
    assert!(matches!(
        listener.next().await,
        Err(StorageError::Database(sqlx::Error::PoolClosed))
    ));
}
