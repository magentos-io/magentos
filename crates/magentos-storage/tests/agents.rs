//! Integration tests for agents, their tokens, and agent-scoped commands.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use magentos_contracts::{
    ActorKind, AgentPrincipal, ChangeLogQuery, ClaimTaskRequest, CreateAgentRequest,
    CreateProjectRequest, CreateRepositoryRequest, CreateTaskRequest, IssueAgentTokenRequest,
    OrganizationId, Principal, ProjectId, ProjectOwner, ProposeChangeRequest, ReleaseTaskRequest,
    TaskId, UpdateAgentRequest,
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
                description: None,
                priority: None,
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
                ..CreateAgentRequest::default()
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

/// Registers an agent that declared the harness and model it runs on.
async fn profiled_agent(
    store: &Store,
    project_id: ProjectId,
    name: &str,
    harness: &str,
    model: &str,
) -> AgentPrincipal {
    let agent = store
        .create_agent(
            project_id,
            CreateAgentRequest {
                name: name.to_owned(),
                harness: Some(harness.to_owned()),
                model: Some(model.to_owned()),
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

fn as_operator() -> ChangeContext {
    ChangeContext {
        principal: Some(Principal::Operator { label: None }),
        request_id: None,
    }
}

fn set_profile(harness: Option<Option<&str>>, model: Option<Option<&str>>) -> UpdateAgentRequest {
    UpdateAgentRequest {
        harness: harness.map(|value| value.map(str::to_owned)),
        model: model.map(|value| value.map(str::to_owned)),
    }
}

fn claim() -> ClaimTaskRequest {
    ClaimTaskRequest {
        requested_lease_seconds: Some(60),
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
            CreateAgentRequest {
                name: "a".into(),
                ..CreateAgentRequest::default()
            },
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
                ..CreateAgentRequest::default()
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

#[sqlx::test(migrations = "../../migrations")]
async fn an_agent_profile_is_snapshotted_on_the_lease_and_the_change(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let task_id = task(&store, project_id).await;
    let holder = profiled_agent(&store, project_id, "local", "opencode", "qwen3-coder-30b").await;

    store
        .claim_task(task_id, holder, claim(), "claim")
        .await
        .unwrap();
    let lease = store.get_task(task_id, None).await.unwrap().lease.unwrap();
    assert_eq!(lease.holder_harness.as_deref(), Some("opencode"));
    assert_eq!(lease.holder_model.as_deref(), Some("qwen3-coder-30b"));
    let listed = store
        .list_tasks(Some(project_id), &TaskListFilter::default())
        .await
        .unwrap()
        .tasks;
    assert_eq!(
        listed[0].lease.as_ref().unwrap().holder_model.as_deref(),
        Some("qwen3-coder-30b"),
        "the task list carries the snapshot too"
    );

    // Upgrading the agent afterwards rewrites neither the lease nor the change.
    let updated = with_change_context(
        as_operator(),
        store.update_agent(
            holder.agent_id,
            set_profile(Some(Some("goose")), Some(Some("llama-3.3-70b"))),
            None,
            "update",
        ),
    )
    .await
    .unwrap();
    assert_eq!(updated.harness.as_deref(), Some("goose"));
    let lease = store.get_task(task_id, None).await.unwrap().lease.unwrap();
    assert_eq!(lease.holder_harness.as_deref(), Some("opencode"));
    assert_eq!(lease.holder_model.as_deref(), Some("qwen3-coder-30b"));

    let change = store
        .propose_change(
            task_id,
            holder,
            ProposeChangeRequest {
                lease_epoch: 1,
                result_sha: "b".repeat(40),
                branch: "magentos/task".to_owned(),
            },
            "propose",
        )
        .await
        .unwrap();
    assert_eq!(change.agent_harness.as_deref(), Some("opencode"));
    assert_eq!(change.agent_model.as_deref(), Some("qwen3-coder-30b"));

    // The snapshot is part of the immutable proposal.
    let error = sqlx::query("UPDATE changes SET agent_model = 'other' WHERE id = $1")
        .bind(change.id.0)
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("immutable"), "{error}");
    let stored = store.get_proposed_change(change.id, None).await.unwrap();
    assert_eq!(stored.agent_model.as_deref(), Some("qwen3-coder-30b"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_next_claim_snapshots_its_own_holder_after_an_operator_release(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let task_id = task(&store, project_id).await;
    let first = profiled_agent(&store, project_id, "first", "opencode", "model-a").await;
    let second = agent(&store, project_id, "second").await.0;

    store
        .claim_task(task_id, first, claim(), "claim-1")
        .await
        .unwrap();
    store
        .release_task_as_operator(task_id, ReleaseTaskRequest { lease_epoch: 1 }, "release")
        .await
        .unwrap();
    let lease = store.get_task(task_id, None).await.unwrap().lease.unwrap();
    assert_eq!(
        lease.holder_model.as_deref(),
        Some("model-a"),
        "a released lease keeps the profile of its last holder"
    );

    // An agent with no profile must not inherit the previous holder's.
    store
        .claim_task(task_id, second, claim(), "claim-2")
        .await
        .unwrap();
    let lease = store.get_task(task_id, None).await.unwrap().lease.unwrap();
    assert_eq!(lease.epoch, 2);
    assert_eq!(lease.holder_harness, None);
    assert_eq!(lease.holder_model, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_update_changes_only_the_fields_it_names(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let agent = profiled_agent(&store, project_id, "local", "opencode", "model-a").await;

    let only_model = store
        .update_agent(
            agent.agent_id,
            set_profile(None, Some(Some("model-b"))),
            None,
            "u1",
        )
        .await
        .unwrap();
    assert_eq!(only_model.harness.as_deref(), Some("opencode"));
    assert_eq!(only_model.model.as_deref(), Some("model-b"));

    let cleared = store
        .update_agent(agent.agent_id, set_profile(Some(None), None), None, "u2")
        .await
        .unwrap();
    assert_eq!(cleared.harness, None);
    assert_eq!(cleared.model.as_deref(), Some("model-b"));

    let listed = store.list_agents(project_id).await.unwrap();
    assert_eq!(listed[0].harness, None);
    assert_eq!(listed[0].model.as_deref(), Some("model-b"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn invalid_profiles_are_refused_and_an_unknown_agent_is_not_found(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let agent = profiled_agent(&store, project_id, "local", "opencode", "model-a").await;

    for bad in ["", "  ", "a\nb", &"a".repeat(101)] {
        let error = store
            .create_agent(
                project_id,
                CreateAgentRequest {
                    name: "other".into(),
                    harness: None,
                    model: Some(bad.to_owned()),
                },
                None,
                "create-bad",
            )
            .await
            .unwrap_err();
        assert!(matches!(error, StorageError::InvalidRequest(_)), "{bad:?}");
        let error = store
            .update_agent(
                agent.agent_id,
                set_profile(Some(Some(bad)), None),
                None,
                "update-bad",
            )
            .await
            .unwrap_err();
        assert!(matches!(error, StorageError::InvalidRequest(_)), "{bad:?}");
    }
    let error = store
        .update_agent(agent.agent_id, UpdateAgentRequest::default(), None, "empty")
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::InvalidRequest(_)));

    let error = store
        .update_agent(
            magentos_contracts::AgentId(Uuid::new_v4()),
            set_profile(Some(Some("goose")), None),
            None,
            "missing",
        )
        .await
        .unwrap_err();
    assert!(matches!(error, StorageError::AgentNotFound));
    let kept = &store.list_agents(project_id).await.unwrap()[0];
    assert_eq!(kept.harness.as_deref(), Some("opencode"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn replaying_an_update_acts_once_and_the_operator_is_attributed(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let agent = profiled_agent(&store, project_id, "local", "opencode", "model-a").await;
    let request = || set_profile(Some(Some("goose")), None);

    let first = with_change_context(
        as_operator(),
        store.update_agent(agent.agent_id, request(), None, "same-key"),
    )
    .await
    .unwrap();
    let replay = with_change_context(
        as_operator(),
        store.update_agent(agent.agent_id, request(), None, "same-key"),
    )
    .await
    .unwrap();
    assert_eq!(first, replay);

    // The same key for another request is refused, not replayed.
    let error = with_change_context(
        as_operator(),
        store.update_agent(
            agent.agent_id,
            set_profile(Some(Some("cline")), None),
            None,
            "same-key",
        ),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, StorageError::IdempotencyKeyReused),
        "{error:?}"
    );

    let entries = store
        .list_changes(&ChangeLogQuery {
            operation: Some("agents.update".to_owned()),
            ..ChangeLogQuery::default()
        })
        .await
        .unwrap()
        .entries;
    let writes: Vec<_> = entries
        .iter()
        .filter(|entry| entry.table == "agents")
        .collect();
    assert_eq!(writes.len(), 1, "the replay wrote nothing");
    assert_eq!(writes[0].actor_kind, Some(ActorKind::Operator));
    let after = writes[0].after.as_ref().unwrap();
    assert_eq!(after["harness"], "goose");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_agent_registered_without_a_profile_has_none(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p1").await;
    let (agent, _) = agent(&store, project_id, "plain").await;

    let listed = store.list_agents(project_id).await.unwrap();
    assert_eq!(listed[0].id, agent.agent_id);
    assert_eq!(listed[0].harness, None);
    assert_eq!(listed[0].model, None);
}
