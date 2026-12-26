//! Versioned documents, subtasks, duties, splits, flows, and feature briefs
//! against a real PostgreSQL.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{BASE_SHA, agent, project, repository, store};
use magentos_contracts::{
    AnswerProposalRequest, ClaimTaskRequest, CreateTaskRequest, DocumentKind, DocumentStatus,
    MaterializeFeatureRequest, NextTaskRequest, Principal, ProposeDocumentRequest,
    RollbackDocumentRequest, SaveDocumentRequest, ScopeRef, SetDocumentStatusRequest,
    SplitTaskRequest, StartFlowRequest, SubtaskSpec, TaskId,
};
use magentos_storage::{StorageError, Store};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn save(scope: ScopeRef, document: Value) -> SaveDocumentRequest {
    SaveDocumentRequest {
        scope,
        document,
        expected_revision: None,
        enforced: None,
        reason: None,
    }
}

async fn put(
    store: &Store,
    kind: DocumentKind,
    name: &str,
    request: SaveDocumentRequest,
) -> Result<magentos_contracts::DocumentResponse, StorageError> {
    store
        .save_document(
            &Principal::Operator,
            kind,
            name,
            request,
            &format!("save-{}", Uuid::new_v4()),
        )
        .await
}

async fn approve(store: &Store, kind: DocumentKind, name: &str, scope: ScopeRef, revision: i64) {
    store
        .set_document_status(
            &Principal::Operator,
            kind,
            name,
            SetDocumentStatusRequest {
                scope,
                status: DocumentStatus::Approved,
                revision,
            },
            &format!("approve-{}", Uuid::new_v4()),
        )
        .await
        .unwrap();
}

/// Saves and approves a document at a scope, returning its revision.
async fn publish(
    store: &Store,
    kind: DocumentKind,
    name: &str,
    scope: ScopeRef,
    document: Value,
) -> i64 {
    let saved = put(store, kind, name, save(scope, document)).await.unwrap();
    approve(store, kind, name, scope, saved.revision).await;
    saved.revision
}

fn limits_direct() -> Value {
    json!({"subtasks": {"mode": "direct"}, "assist": {"enabled": true}})
}

async fn make_task(
    store: &Store,
    repository: magentos_contracts::RepositoryId,
    title: &str,
) -> TaskId {
    store
        .create_task(
            CreateTaskRequest {
                parent_task_id: None,
                kind: None,
                assigned_agent_id: None,
                repository_id: repository,
                title: title.to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            &format!("task-{}", Uuid::new_v4()),
        )
        .await
        .unwrap()
        .id
}

async fn status_of(pool: &PgPool, task: TaskId) -> String {
    sqlx::query_scalar("SELECT status FROM tasks WHERE id = $1")
        .bind(task.0)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn set_status(pool: &PgPool, task: TaskId, status: &str) {
    sqlx::query("UPDATE tasks SET status = $2 WHERE id = $1")
        .bind(task.0)
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn documents_keep_a_history_and_roll_back(pool: PgPool) {
    let store = store(&pool).await;
    let scope = ScopeRef::TENANT;
    let one = put(
        &store,
        DocumentKind::Limits,
        "default",
        save(scope, json!({})),
    )
    .await
    .unwrap();
    assert_eq!(one.revision, 1);
    // The same document again is not a new revision.
    let same = put(
        &store,
        DocumentKind::Limits,
        "default",
        save(scope, json!({})),
    )
    .await
    .unwrap();
    assert_eq!(same.revision, 1);
    let two = put(
        &store,
        DocumentKind::Limits,
        "default",
        SaveDocumentRequest {
            expected_revision: Some(1),
            reason: Some("raise".to_owned()),
            ..save(scope, json!({"subtasks": {"max_children": 6}}))
        },
    )
    .await
    .unwrap();
    assert_eq!(two.revision, 2);
    // A save over a revision the author did not see is refused.
    let stale = put(
        &store,
        DocumentKind::Limits,
        "default",
        SaveDocumentRequest {
            expected_revision: Some(1),
            ..save(scope, json!({"subtasks": {"max_children": 5}}))
        },
    )
    .await;
    assert!(matches!(stale, Err(StorageError::DocumentConflict(_))));
    let restored = store
        .rollback_document(
            &Principal::Operator,
            DocumentKind::Limits,
            "default",
            RollbackDocumentRequest { scope, revision: 1 },
            "rollback-1",
        )
        .await
        .unwrap();
    assert_eq!(restored.revision, 3);
    assert_eq!(restored.document, json!({}));
    let history = store
        .list_revisions(DocumentKind::Limits, scope, "default", None, 10)
        .await
        .unwrap();
    assert_eq!(history.revisions.len(), 3);
    assert_eq!(history.revisions[0].restored_from, Some(1));
    assert_eq!(history.revisions[1].reason.as_deref(), Some("raise"));
    let diff = store
        .diff_revisions(DocumentKind::Limits, scope, "default", 1, 2)
        .await
        .unwrap();
    assert_eq!(diff.changes.len(), 1);
    assert_eq!(diff.changes[0].path, "/subtasks");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_document_that_breaks_its_kinds_rules_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let refused = put(
        &store,
        DocumentKind::Limits,
        "default",
        save(
            ScopeRef::TENANT,
            json!({"autonomy": {"classes": {"security_and_access": "autonomous"}}}),
        ),
    )
    .await;
    assert!(matches!(refused, Err(StorageError::DocumentRefused(_))));
    let refused = put(
        &store,
        DocumentKind::DutyMatrix,
        "default",
        save(
            ScopeRef::TENANT,
            json!({"duties": {"planner": {"kinds": ["work"]}}}),
        ),
    )
    .await;
    assert!(matches!(refused, Err(StorageError::DocumentRefused(_))));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn inner_scopes_only_narrow_and_a_locked_document_blocks_them(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "narrow").await;
    let inner = ScopeRef::project(project_id.0);
    // The deployment allows `propose` and locks nothing: the project may
    // tighten, never loosen.
    publish(
        &store,
        DocumentKind::Limits,
        "default",
        ScopeRef::TENANT,
        json!({"subtasks": {"mode": "propose", "max_children": 6}}),
    )
    .await;
    let looser = put(
        &store,
        DocumentKind::Limits,
        "default",
        save(inner, json!({"subtasks": {"mode": "direct"}})),
    )
    .await;
    assert!(matches!(looser, Err(StorageError::DocumentRefused(_))));
    let tighter = put(
        &store,
        DocumentKind::Limits,
        "default",
        save(
            inner,
            json!({"subtasks": {"mode": "propose", "max_children": 3}}),
        ),
    )
    .await;
    assert!(tighter.is_ok());
    // Locked at the deployment, nothing below changes.
    let locked = put(
        &store,
        DocumentKind::Limits,
        "default",
        SaveDocumentRequest {
            enforced: Some(true),
            ..save(
                ScopeRef::TENANT,
                json!({"subtasks": {"mode": "propose", "max_children": 6}}),
            )
        },
    )
    .await
    .unwrap();
    approve(
        &store,
        DocumentKind::Limits,
        "default",
        ScopeRef::TENANT,
        locked.revision,
    )
    .await;
    let blocked = put(
        &store,
        DocumentKind::Limits,
        "default",
        save(inner, json!({"subtasks": {"mode": "off"}})),
    )
    .await;
    assert!(matches!(blocked, Err(StorageError::DocumentRefused(_))));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_proposal_becomes_a_revision_only_when_a_person_accepts_it(pool: PgPool) {
    let store = store(&pool).await;
    let scope = ScopeRef::TENANT;
    let proposal = store
        .propose_document(
            &Principal::Operator,
            DocumentKind::Limits,
            "default",
            ProposeDocumentRequest {
                scope,
                document: json!({"subtasks": {"max_children": 4}}),
                reason: Some("agents split too much".to_owned()),
            },
            "propose-1",
        )
        .await
        .unwrap();
    assert!(
        store
            .get_document(DocumentKind::Limits, scope, "default")
            .await
            .is_err()
    );
    let answered = store
        .answer_proposal(
            &Principal::Operator,
            proposal.id,
            AnswerProposalRequest { accept: true },
            "answer-1",
        )
        .await
        .unwrap();
    assert_eq!(answered.accepted_revision, Some(1));
    let again = store
        .answer_proposal(
            &Principal::Operator,
            proposal.id,
            AnswerProposalRequest { accept: false },
            "answer-2",
        )
        .await;
    assert!(matches!(again, Err(StorageError::DocumentConflict(_))));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_parent_waits_for_its_subtasks_and_completes_with_them(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "tree").await;
    let repository_id = repository(&store, project_id, "tree").await;
    let worker = agent(&store, project_id, "dev").await;
    let parent = make_task(&store, repository_id, "parent").await;
    let child = store
        .create_task(
            CreateTaskRequest {
                parent_task_id: Some(parent),
                kind: None,
                assigned_agent_id: None,
                repository_id,
                title: "child".to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            "child-1",
        )
        .await
        .unwrap()
        .id;
    let claim = store
        .claim_task(parent, worker, ClaimTaskRequest::default(), "claim-parent")
        .await;
    assert!(matches!(claim, Err(StorageError::TaskWaitsOnDependencies)));
    set_status(&pool, child, "completed").await;
    assert_eq!(status_of(&pool, parent).await, "completed");
    // A subtask goes under an open task of its own repository only.
    let elsewhere = repository(&store, project_id, "other").await;
    let wrong = store
        .create_task(
            CreateTaskRequest {
                parent_task_id: Some(child),
                kind: None,
                assigned_agent_id: None,
                repository_id: elsewhere,
                title: "x".to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            "child-2",
        )
        .await;
    assert!(wrong.is_err());
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_duty_claims_only_its_kinds(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "duty").await;
    let repository_id = repository(&store, project_id, "duty").await;
    let planner = store
        .create_agent(
            project_id,
            magentos_contracts::CreateAgentRequest {
                name: "planner".to_owned(),
                duty: Some("planner".to_owned()),
                ..Default::default()
            },
            None,
            "agent-planner",
        )
        .await
        .unwrap();
    assert_eq!(planner.duty, "planner");
    let principal = magentos_contracts::AgentPrincipal {
        agent_id: planner.id,
        project_id,
    };
    let work = make_task(&store, repository_id, "work").await;
    let by_id = store
        .claim_task(work, principal, ClaimTaskRequest::default(), "claim-work")
        .await;
    assert!(matches!(by_id, Err(StorageError::DutyCannotClaim(_))));
    let next = store
        .next_task(principal, NextTaskRequest::default(), "next-1")
        .await
        .unwrap();
    assert!(next.claimed.is_none(), "a planner is offered no work task");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_split_creates_subtasks_within_the_limits(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "split").await;
    let repository_id = repository(&store, project_id, "split").await;
    let parent = make_task(&store, repository_id, "big").await;
    let spec = |title: &str, depends_on: Vec<u32>| SubtaskSpec {
        title: title.to_owned(),
        description: None,
        priority: Some(50),
        depends_on,
    };
    let request = |subtasks| SplitTaskRequest {
        subtasks,
        reason: Some("too big".to_owned()),
        dry_run: false,
        planning_task_id: None,
        lease_epoch: None,
    };
    publish(
        &store,
        DocumentKind::Limits,
        "default",
        ScopeRef::TENANT,
        json!({"subtasks": {"mode": "direct", "max_children": 3}}),
    )
    .await;
    // A dry run creates nothing and says how the split stands.
    let dry = store
        .split_task(
            &Principal::Operator,
            parent,
            SplitTaskRequest {
                dry_run: true,
                ..request(vec![spec("a", vec![]), spec("b", vec![0])])
            },
            "split-dry",
        )
        .await
        .unwrap();
    assert!(dry.dry_run && dry.children.is_empty());
    assert_eq!(dry.usage.children, 2);
    let over = store
        .split_task(
            &Principal::Operator,
            parent,
            request(vec![
                spec("a", vec![]),
                spec("b", vec![]),
                spec("c", vec![]),
                spec("d", vec![]),
            ]),
            "split-over",
        )
        .await;
    assert!(matches!(over, Err(StorageError::SplitLimit(_))));
    let done = store
        .split_task(
            &Principal::Operator,
            parent,
            request(vec![spec("a", vec![]), spec("b", vec![0])]),
            "split-1",
        )
        .await
        .unwrap();
    assert_eq!(done.children.len(), 2);
    // A subtask never outranks its parent (priority 0), and the second waits for the first.
    assert!(done.children.iter().all(|child| child.priority == 0));
    let waits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM task_dependencies WHERE task_id = $1")
            .bind(done.children[1].id.0)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(waits, 1);
    // A task is split once.
    let twice = store
        .split_task(
            &Principal::Operator,
            parent,
            request(vec![spec("e", vec![])]),
            "split-2",
        )
        .await;
    assert!(matches!(twice, Err(StorageError::SplitLimit(_))));
    // Both refusals were recorded, though their transactions rolled back; a
    // dry run is not a refusal.
    let refusals: Vec<(String,)> = sqlx::query_as(
        "SELECT payload->>'kind' FROM events
         WHERE aggregate_id = $1 AND event_type = 'io.magentos.task.split_refused.v1'
         ORDER BY id",
    )
    .bind(parent.0)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        refusals,
        [("limit".to_owned(),), ("limit".to_owned(),)],
        "one event per refused split"
    );
    // The same key replays the same answer.
    let replay = store
        .split_task(
            &Principal::Operator,
            parent,
            request(vec![spec("a", vec![]), spec("b", vec![0])]),
            "split-1",
        )
        .await
        .unwrap();
    assert_eq!(replay.children[0].id, done.children[0].id);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_agent_splits_only_with_the_duty_the_mode_and_the_lease(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "agent-split").await;
    let repository_id = repository(&store, project_id, "agent-split").await;
    let parent = make_task(&store, repository_id, "big").await;
    let developer = agent(&store, project_id, "dev").await;
    let request = SplitTaskRequest {
        subtasks: vec![SubtaskSpec {
            title: "a".to_owned(),
            description: None,
            priority: None,
            depends_on: vec![],
        }],
        reason: None,
        dry_run: false,
        planning_task_id: Some(parent),
        lease_epoch: Some(1),
    };
    // Mode `off` by default: no agent splits.
    let refused = store
        .split_task(
            &Principal::Agent(developer),
            parent,
            request.clone(),
            "agent-split-1",
        )
        .await;
    assert!(matches!(refused, Err(StorageError::SplitForbidden(_))));
    publish(
        &store,
        DocumentKind::Limits,
        "default",
        ScopeRef::TENANT,
        limits_direct(),
    )
    .await;
    // A developer's duty does not hold the capability.
    let refused = store
        .split_task(
            &Principal::Agent(developer),
            parent,
            request,
            "agent-split-2",
        )
        .await;
    assert!(matches!(refused, Err(StorageError::SplitForbidden(_))));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn needs_split_makes_a_plan_task_only_when_the_limits_allow(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "needs").await;
    let repository_id = repository(&store, project_id, "needs").await;
    let worker = agent(&store, project_id, "dev").await;
    let parent = make_task(&store, repository_id, "big").await;
    let lease = store
        .claim_task(parent, worker, ClaimTaskRequest::default(), "claim-big")
        .await
        .unwrap();
    let ask = |key: &str| {
        let request = magentos_contracts::NeedsSplitRequest {
            lease_epoch: lease.lease_epoch,
            reason: "too wide".to_owned(),
            files: 500,
            lines: 90_000,
            top_level_dirs: 12,
        };
        let store = store.clone();
        let key = key.to_owned();
        async move {
            store
                .request_split(worker, parent, request, &key)
                .await
                .unwrap()
        }
    };
    assert!(ask("needs-off").await.plan_task.is_none(), "off by default");
    publish(
        &store,
        DocumentKind::Limits,
        "default",
        ScopeRef::TENANT,
        limits_direct(),
    )
    .await;
    let made = ask("needs-on").await.plan_task.expect("a plan task");
    assert_eq!(made.kind, magentos_contracts::TaskKind::Plan);
    assert_eq!(made.parent_task_id, Some(parent));
    assert!(
        ask("needs-again").await.plan_task.is_none(),
        "one at a time"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_flow_runs_step_by_step_and_waits_at_its_gates(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "flow").await;
    let repository_id = repository(&store, project_id, "flow").await;
    let root = make_task(&store, repository_id, "feature").await;
    let run = store
        .start_flow(
            &Principal::Operator,
            root,
            StartFlowRequest {
                flow: "design-plan-build".to_owned(),
            },
            "flow-start",
        )
        .await
        .unwrap();
    assert_eq!(run.step_id, "design");
    let design = run.current_task_id.expect("the design step has a task");
    // Nothing moves while the step's task is open.
    assert_eq!(store.advance_flows(10).await.unwrap(), 0);
    set_status(&pool, design, "completed").await;
    assert_eq!(store.advance_flows(10).await.unwrap(), 1);
    let run = store.get_flow_run(root).await.unwrap();
    assert_eq!(run.step_id, "plan");
    assert_eq!(
        run.status,
        magentos_contracts::FlowRunStatus::WaitingApproval
    );
    // The root does not complete while the run goes on.
    assert_ne!(status_of(&pool, root).await, "completed");
    let run = store
        .approve_flow_step(&Principal::Operator, root, "flow-approve-1")
        .await
        .unwrap();
    let plan = run.current_task_id.expect("the plan step has a task");
    set_status(&pool, plan, "completed").await;
    store.advance_flows(10).await.unwrap();
    let run = store
        .approve_flow_step(&Principal::Operator, root, "flow-approve-2")
        .await
        .unwrap();
    assert_eq!(run.step_id, "build");
    set_status(&pool, run.current_task_id.unwrap(), "completed").await;
    store.advance_flows(10).await.unwrap();
    let run = store.get_flow_run(root).await.unwrap();
    assert_eq!(run.status, magentos_contracts::FlowRunStatus::Completed);
    assert_eq!(status_of(&pool, root).await, "completed");
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_flow_the_matrix_cannot_staff_does_not_start(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "fit").await;
    let repository_id = repository(&store, project_id, "fit").await;
    let root = make_task(&store, repository_id, "feature").await;
    // The organization takes `design` away from the architect.
    publish(
        &store,
        DocumentKind::DutyMatrix,
        "default",
        ScopeRef::TENANT,
        json!({"duties": {"architect": {"kinds": [], "capabilities": []}}}),
    )
    .await;
    let refused = store
        .start_flow(
            &Principal::Operator,
            root,
            StartFlowRequest {
                flow: "design-plan-build".to_owned(),
            },
            "flow-start",
        )
        .await;
    assert!(matches!(refused, Err(StorageError::DocumentRefused(_))));
    // A run pins the flow it started with: editing the document later changes nothing.
    let solo = store
        .start_flow(
            &Principal::Operator,
            root,
            StartFlowRequest {
                flow: "solo".to_owned(),
            },
            "flow-start-solo",
        )
        .await
        .unwrap();
    assert_eq!(solo.flow_revision, 0);
}

fn brief(decision_class: &str, answered_by_person: bool) -> Value {
    let mut decision = json!({
        "id": "d1", "class": decision_class, "question": "Which?",
        "options": [{"label": "A", "recommended": true}, {"label": "B"}],
    });
    if answered_by_person {
        decision["answer"] = json!({"choice": "A", "by": "person"});
    }
    json!({
        "title": "Login", "goal": "Let people sign in", "criteria": ["it works"],
        "decisions": [decision],
        "tasks": [{"title": "Schema"}, {"title": "API", "depends_on": [0]}],
    })
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_brief_becomes_tasks_only_when_decisions_that_ask_have_a_persons_answer(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "feature").await;
    let repository_id = repository(&store, project_id, "feature").await;
    let scope = ScopeRef::repository(repository_id.0);
    let materialize = |revision: i64, key: &str| {
        let store = store.clone();
        let key = key.to_owned();
        async move {
            store
                .materialize_feature(
                    &Principal::Operator,
                    MaterializeFeatureRequest {
                        repository_id,
                        scope,
                        name: "login".to_owned(),
                        revision,
                        base_sha: BASE_SHA.to_owned(),
                    },
                    &key,
                )
                .await
        }
    };
    // A data-model decision asks; nobody answered.
    let revision = publish(
        &store,
        DocumentKind::FeatureBrief,
        "login",
        scope,
        brief("data_model", false),
    )
    .await;
    let refused = materialize(revision, "mat-1").await;
    assert!(
        matches!(&refused, Err(StorageError::DocumentRefused(message)) if message.contains("needs a person")),
        "{refused:?}"
    );
    // A person answers: the answer is the next revision, a draft again.
    let answered = store
        .answer_decision(
            &Principal::Operator,
            "login",
            magentos_contracts::AnswerDecisionRequest {
                scope,
                decision_id: "d1".to_owned(),
                choice: "A".to_owned(),
                rationale: None,
                expected_revision: revision,
            },
            "answer-d1",
        )
        .await
        .unwrap();
    assert_eq!(answered.status, DocumentStatus::Draft);
    let unapproved = materialize(answered.revision, "mat-2").await;
    assert!(matches!(unapproved, Err(StorageError::DocumentRefused(_))));
    approve(
        &store,
        DocumentKind::FeatureBrief,
        "login",
        scope,
        answered.revision,
    )
    .await;
    let made = materialize(answered.revision, "mat-3").await.unwrap();
    assert_eq!(made.children.len(), 2);
    assert!(
        made.children
            .iter()
            .all(|child| child.parent_task_id == Some(made.root.id))
    );
    assert_eq!(made.brief_revision, answered.revision);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_proposed_split_creates_nothing_until_a_person_accepts_it(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "propose-split").await;
    let repository_id = repository(&store, project_id, "propose-split").await;
    let parent = make_task(&store, repository_id, "big").await;
    let planner = agent(&store, project_id, "planner").await;
    sqlx::query("UPDATE agents SET duty = 'planner' WHERE id = $1")
        .bind(planner.agent_id.0)
        .execute(&pool)
        .await
        .unwrap();
    publish(
        &store,
        DocumentKind::Limits,
        "default",
        ScopeRef::TENANT,
        json!({"subtasks": {"mode": "propose"}, "assist": {"enabled": true}}),
    )
    .await;
    // The plan task the agent holds the lease of.
    let plan = store
        .create_task(
            CreateTaskRequest {
                parent_task_id: Some(parent),
                kind: Some(magentos_contracts::TaskKind::Plan),
                assigned_agent_id: None,
                repository_id,
                title: "Split: big".to_owned(),
                base_sha: BASE_SHA.to_owned(),
                description: None,
                priority: None,
                external_link: None,
                environment: None,
            },
            "propose-plan",
        )
        .await
        .unwrap()
        .id;
    sqlx::query(
        "INSERT INTO leases (resource_type, resource_id, holder_id, epoch, expires_at)
         VALUES ('task', $1, $2, 1, now() + interval '1 hour')",
    )
    .bind(plan.0)
    .bind(planner.agent_id.0)
    .execute(&pool)
    .await
    .unwrap();
    let request = SplitTaskRequest {
        subtasks: vec![
            SubtaskSpec {
                title: "first".to_owned(),
                description: None,
                priority: None,
                depends_on: vec![],
            },
            SubtaskSpec {
                title: "second".to_owned(),
                description: None,
                priority: None,
                depends_on: vec![0],
            },
        ],
        reason: Some("too wide".to_owned()),
        dry_run: false,
        planning_task_id: Some(plan),
        lease_epoch: Some(1),
    };

    let proposed = store
        .split_task(
            &Principal::Agent(planner),
            parent,
            request.clone(),
            "propose-1",
        )
        .await
        .unwrap();
    let proposal = proposed.proposal_id.expect("a proposal, not subtasks");
    assert!(proposed.children.is_empty());
    assert_eq!(status_of(&pool, plan).await, "completed");
    let made: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tasks WHERE parent_task_id = $1 AND title IN ('first', 'second')",
    )
    .bind(parent.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(made, 0, "nothing is made before a person answers");

    // A replay returns the same proposal.
    let replay = store
        .split_task(&Principal::Agent(planner), parent, request, "propose-1")
        .await
        .unwrap();
    assert_eq!(replay.proposal_id, Some(proposal));

    // An agent cannot answer.
    let refused = store
        .answer_split_proposal(
            &Principal::Agent(planner),
            parent,
            proposal,
            magentos_contracts::AnswerSplitProposalRequest { accept: true },
            "propose-agent",
        )
        .await;
    assert!(matches!(refused, Err(StorageError::SplitForbidden(_))));

    let listed = store.list_split_proposals(parent).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].status,
        magentos_contracts::SplitProposalStatus::Pending
    );

    let accepted = store
        .answer_split_proposal(
            &Principal::Operator,
            parent,
            proposal,
            magentos_contracts::AnswerSplitProposalRequest { accept: true },
            "propose-accept",
        )
        .await
        .unwrap();
    assert_eq!(
        accepted.status,
        magentos_contracts::SplitProposalStatus::Accepted
    );
    let made: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tasks WHERE parent_task_id = $1 AND title IN ('first', 'second')",
    )
    .bind(parent.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(made, 2);

    // Answered once.
    let again = store
        .answer_split_proposal(
            &Principal::Operator,
            parent,
            proposal,
            magentos_contracts::AnswerSplitProposalRequest { accept: false },
            "propose-again",
        )
        .await;
    assert!(matches!(again, Err(StorageError::SplitForbidden(_))));
}
