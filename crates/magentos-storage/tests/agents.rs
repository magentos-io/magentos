//! Integration tests for agents, their tokens, and agent-scoped commands.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    ActorKind, AgentPrincipal, ChangeLogQuery, ClaimTaskRequest, CreateAgentRequest,
    CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, IssueAgentTokenRequest,
    OrganizationId, Principal, ProjectId, ProjectOwner, TaskId,
};
use magentos_storage::{ChangeContext, StorageError, Store, TaskListFilter, with_change_context};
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

async fn task(store: &Store, project_id: ProjectId) -> TaskId {
    let repository = store
        .create_repository(
            CreateRepositoryRequest {
                project_id,
                name: "repo".to_owned(),
                git_remote_url: "https://example.com/repo.git".parse().unwrap(),
                default_ref: None,
                connection_id: None,
            },
            &format!("repository-{}", project_id.0),
        )
        .await
        .unwrap();
    store
        .create_task(
            CreateTaskRequest {
                repository_id: repository.id,
                title: "task".to_owned(),
                base_sha: "a".repeat(40),
                external_link: None,
            },
            &format!("task-{}", project_id.0),
        )
        .await
        .unwrap()
        .id
}

/// Registers an agent and returns it with a freshly issued token.
async fn agent(store: &Store, project_id: ProjectId, name: &str) -> (AgentPrincipal, String) {
    let agent = store
        .create_agent(
            project_id,
            CreateAgentRequest {
                name: name.to_owned(),
            },
            None,
            &format!("agent-{name}"),
        )
        .await
        .unwrap();
    let issued = store
        .issue_agent_token(
            agent.id,
            IssueAgentTokenRequest::default(),
            None,
            &format!("token-{name}"),
        )
        .await
        .unwrap();
    let principal = AgentPrincipal {
        agent_id: agent.id,
        project_id,
    };
    (
        principal,
        issued.token.expect("the issuing call returns the token"),
    )
}

fn claim() -> ClaimTaskRequest {
    ClaimTaskRequest {
        requested_lease_seconds: 60,
    }
}

fn as_agent(agent: AgentPrincipal) -> ChangeContext {
    ChangeContext {
        principal: Some(Principal::Agent(agent)),
        request_id: None,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_issued_token_authenticates_its_agent_and_is_shown_once(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (expected, token) = agent(&store, project_id, "claude").await;

    assert!(token.starts_with("mag_"));
    assert_eq!(
        store.authenticate_agent(&token).await.unwrap(),
        Some(expected)
    );

    let replayed = store
        .issue_agent_token(
            expected.agent_id,
            IssueAgentTokenRequest::default(),
            None,
            "token-claude",
        )
        .await
        .unwrap();
    assert!(
        replayed.token.is_none(),
        "a replay never shows the token again"
    );
    let listed = store.list_agent_tokens(expected.agent_id).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, replayed.id);
    assert!(listed[0].token.is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn neither_the_token_nor_its_hash_is_kept_outside_its_row(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (_, token) = agent(&store, project_id, "claude").await;
    let hash: String = sqlx::query_scalar("SELECT token_hash FROM agent_tokens")
        .fetch_one(&pool)
        .await
        .unwrap();

    for table in ["idempotency_keys", "change_log", "events"] {
        for secret in [&token, &hash] {
            let leaks: i64 = sqlx::query_scalar(&format!(
                "SELECT count(*) FROM {table} row WHERE row::text LIKE '%' || $1 || '%'"
            ))
            .bind(secret)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(leaks, 0, "{table} holds a secret");
        }
    }
    // The secret part never reaches the token row either: only its hash does.
    let secret = token.rsplit('_').next().unwrap();
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_tokens row WHERE row::text LIKE '%' || $1 || '%'",
    )
    .bind(secret)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn revoked_expired_and_disabled_tokens_are_refused_immediately(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;

    let (revoked, token) = agent(&store, project_id, "revoked").await;
    let token_id = store.list_agent_tokens(revoked.agent_id).await.unwrap()[0].id;
    store
        .revoke_agent_token(token_id, None, "revoke")
        .await
        .unwrap();
    assert_eq!(store.authenticate_agent(&token).await.unwrap(), None);
    // Revoking again keeps the first time and still succeeds.
    let again = store
        .revoke_agent_token(token_id, None, "revoke-2")
        .await
        .unwrap();
    assert!(again.revoked_at.is_some());

    let (expiring, token) = agent(&store, project_id, "expiring").await;
    assert!(store.authenticate_agent(&token).await.unwrap().is_some());
    sqlx::query(
        "UPDATE agent_tokens SET expires_at = now() - interval '1 second' WHERE agent_id = $1",
    )
    .bind(expiring.agent_id.0)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(store.authenticate_agent(&token).await.unwrap(), None);

    let (disabled, token) = agent(&store, project_id, "disabled").await;
    store
        .disable_agent(disabled.agent_id, None, "disable")
        .await
        .unwrap();
    assert_eq!(store.authenticate_agent(&token).await.unwrap(), None);
    let error = store
        .issue_agent_token(
            disabled.agent_id,
            IssueAgentTokenRequest::default(),
            None,
            "token-after-disable",
        )
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::AgentDisabled));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_token_expires_in_database_time(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let created = store
        .create_agent(
            project_id,
            CreateAgentRequest { name: "a".into() },
            None,
            "agent",
        )
        .await
        .unwrap();
    let issued = store
        .issue_agent_token(
            created.id,
            IssueAgentTokenRequest {
                expires_in_seconds: Some(3600),
            },
            None,
            "token",
        )
        .await
        .unwrap();

    let lifetime = issued.expires_at.unwrap() - issued.created_at;
    assert_eq!(lifetime.num_seconds(), 3600);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_forged_or_malformed_token_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (_, token) = agent(&store, project_id, "claude").await;
    let prefix = &token[..13];

    for presented in [
        format!("{prefix}{}", "x".repeat(32)),
        token.to_uppercase(),
        format!("{token}x"),
        "not-a-token".to_owned(),
        String::new(),
    ] {
        assert_eq!(
            store.authenticate_agent(&presented).await.unwrap(),
            None,
            "{presented}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_agent_cannot_reach_another_projects_task(pool: PgPool) {
    let store = store(&pool).await;
    let first = project(&store, "p1").await;
    let second = project(&store, "p2").await;
    let task_id = task(&store, first).await;
    let (outsider, _) = agent(&store, second, "outsider").await;

    let error = store
        .claim_task(task_id, outsider, claim(), "claim")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::TaskNotFound));
    let error = store.get_task(task_id, Some(second)).await.unwrap_err();
    assert!(matches!(error, StorageError::TaskNotFound));
    assert!(
        store
            .list_tasks(Some(second), &TaskListFilter::default())
            .await
            .unwrap()
            .tasks
            .is_empty()
    );
    assert_eq!(
        store
            .list_tasks(Some(first), &TaskListFilter::default())
            .await
            .unwrap()
            .tasks
            .len(),
        1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_agent_never_receives_another_agents_stored_response(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let task_id = task(&store, project_id).await;
    let (first, _) = agent(&store, project_id, "first").await;
    let (second, _) = agent(&store, project_id, "second").await;

    with_change_context(
        as_agent(first),
        store.claim_task(task_id, first, claim(), "shared"),
    )
    .await
    .unwrap();
    let error = with_change_context(
        as_agent(second),
        store.claim_task(task_id, second, claim(), "shared"),
    )
    .await
    .unwrap_err();

    // The second agent's call ran as its own command and met the first lease.
    assert!(matches!(error, StorageError::TaskAlreadyClaimed));
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_agents_claim_is_attributed_to_the_agent(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let task_id = task(&store, project_id).await;
    let (holder, _) = agent(&store, project_id, "holder").await;

    with_change_context(
        as_agent(holder),
        store.claim_task(task_id, holder, claim(), "claim"),
    )
    .await
    .unwrap();

    let entries = store
        .list_changes(&ChangeLogQuery {
            operation: Some("tasks.claim".to_owned()),
            ..ChangeLogQuery::default()
        })
        .await
        .unwrap()
        .entries;
    assert!(!entries.is_empty());
    for entry in entries {
        assert_eq!(entry.actor_kind, Some(ActorKind::Agent));
        assert_eq!(entry.actor, Some(holder.agent_id.0));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn agent_names_are_unique_per_project_and_go_with_a_forced_delete(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (_, _) = agent(&store, project_id, "claude").await;

    let error = store
        .create_agent(
            project_id,
            CreateAgentRequest {
                name: "claude".into(),
            },
            None,
            "dup",
        )
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::AgentNameTaken));

    let error = store
        .delete_project(project_id, false, "delete")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::ResourceHasDependents));
    store
        .delete_project(project_id, true, "delete-force")
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM agents")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}
