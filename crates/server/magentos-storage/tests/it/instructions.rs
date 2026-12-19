//! Instructions against a real PostgreSQL: drafts and approval, assignments
//! and the lock of a name, what the holder of a task's lease receives, the
//! delivery event, the limits, and the view of a node.
//!
//! Requires `DATABASE_URL` to point at a server where the role may create
//! databases; each test runs in its own freshly migrated database.

use crate::common;

use common::{BASE_SHA, agent, project, repository, store};
use magentos_contracts::{
    AgentPrincipal, ClaimTaskRequest, CreateInstructionRequest, CreateTaskRequest,
    InstructionAssignment, InstructionOrigin, InstructionScope, InstructionStatus, OrganizationId,
    RepositoryId, TaskId, UpdateInstructionRequest,
};
use magentos_storage::{StorageError, Store};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORGANIZATION: OrganizationId = OrganizationId(Uuid::nil());
const DELIVERED: &str = "io.magentos.instruction.delivered.v1";

fn request(name: &str, body: &str) -> CreateInstructionRequest {
    CreateInstructionRequest {
        name: name.to_owned(),
        description: format!("about {name}"),
        body: body.to_owned(),
    }
}

/// A new approved instruction `name` with `body`.
async fn approved(store: &Store, name: &str, body: &str) -> Uuid {
    let key = Uuid::new_v4();
    let created = store
        .create_instruction(
            ORGANIZATION,
            &request(name, body),
            None,
            &format!("c-{key}"),
        )
        .await
        .unwrap();
    store
        .approve_instruction(created.id, &created.content_hash, None, &format!("a-{key}"))
        .await
        .unwrap()
        .id
}

fn at(scope: InstructionScope, scope_id: Uuid) -> InstructionAssignment {
    InstructionAssignment {
        scope,
        scope_id,
        locked: false,
    }
}

fn locked_at_organization() -> InstructionAssignment {
    InstructionAssignment {
        scope: InstructionScope::Organization,
        scope_id: ORGANIZATION.0,
        locked: true,
    }
}

async fn assign(
    store: &Store,
    id: Uuid,
    assignment: InstructionAssignment,
) -> Result<InstructionAssignment, StorageError> {
    store
        .assign_instruction(id, assignment, None, &Uuid::new_v4().to_string())
        .await
}

async fn task_in(store: &Store, repository_id: RepositoryId, key: &str) -> TaskId {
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

async fn claim(store: &Store, task_id: TaskId, holder: AgentPrincipal) -> i64 {
    store
        .claim_task(
            task_id,
            holder,
            ClaimTaskRequest {
                requested_lease_seconds: None,
            },
            &format!("claim-{}", task_id.0),
        )
        .await
        .unwrap()
        .lease_epoch
}

async fn received(
    store: &Store,
    task_id: TaskId,
    holder: AgentPrincipal,
    epoch: i64,
) -> Vec<(String, String, InstructionScope)> {
    store
        .task_instructions(task_id, holder, epoch)
        .await
        .unwrap()
        .instructions
        .into_iter()
        .map(|block| (block.name, block.body, block.scope))
        .collect()
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn events(pool: &PgPool, event_type: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE event_type = $1")
        .bind(event_type)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn owned(rows: &[(&str, &str, InstructionScope)]) -> Vec<(String, String, InstructionScope)> {
    rows.iter()
        .map(|(name, body, scope)| ((*name).to_owned(), (*body).to_owned(), *scope))
        .collect()
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn an_instruction_is_a_draft_until_approved_and_a_change_makes_it_one_again(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;

    let created = store
        .create_instruction(ORGANIZATION, &request("style", "Be terse."), None, "c-1")
        .await
        .unwrap();
    assert_eq!(
        (created.status, created.version),
        (InstructionStatus::Draft, 1)
    );
    // A name is not unique in the organisation; a replay is the same one.
    let other = store
        .create_instruction(ORGANIZATION, &request("style", "Other."), None, "c-2")
        .await
        .unwrap();
    assert_ne!(other.id, created.id);
    let replay = store
        .create_instruction(ORGANIZATION, &request("style", "Be terse."), None, "c-1")
        .await
        .unwrap();
    assert_eq!(replay.id, created.id);

    assign(
        &store,
        created.id,
        at(InstructionScope::Project, project_id.0),
    )
    .await
    .unwrap();
    // A draft is not delivered.
    let first = task_in(&store, repository_id, "1").await;
    let epoch = claim(&store, first, holder).await;
    assert!(received(&store, first, holder, epoch).await.is_empty());

    // A person approves what they read: a stale hash is refused.
    assert!(
        store
            .approve_instruction(created.id, "not-the-hash", None, "a-1")
            .await
            .is_err()
    );
    let approved = store
        .approve_instruction(created.id, &created.content_hash, None, "a-2")
        .await
        .unwrap();
    assert_eq!(approved.status, InstructionStatus::Approved);
    assert_eq!(
        received(&store, first, holder, epoch).await,
        owned(&[("style", "Be terse.", InstructionScope::Project)])
    );

    // The same text changes nothing; a description alone keeps it approved;
    // a new body is version 2, a draft, and no longer delivered.
    let same = UpdateInstructionRequest {
        description: "about style".to_owned(),
        body: "Be terse.".to_owned(),
    };
    let unchanged = store
        .update_instruction(created.id, &same, None, "u-1")
        .await
        .unwrap();
    assert_eq!(unchanged.updated_at, approved.updated_at);
    let described = store
        .update_instruction(
            created.id,
            &UpdateInstructionRequest {
                description: "How we write.".to_owned(),
                ..same.clone()
            },
            None,
            "u-2",
        )
        .await
        .unwrap();
    assert_eq!(
        (described.version, described.status),
        (1, InstructionStatus::Approved)
    );
    let changed = store
        .update_instruction(
            created.id,
            &UpdateInstructionRequest {
                description: "How we write.".to_owned(),
                body: "Be very terse.".to_owned(),
            },
            None,
            "u-3",
        )
        .await
        .unwrap();
    assert_eq!(
        (changed.version, changed.status, changed.approved_by),
        (2, InstructionStatus::Draft, None)
    );
    let second = task_in(&store, repository_id, "2").await;
    let epoch = claim(&store, second, holder).await;
    assert!(received(&store, second, holder, epoch).await.is_empty());
    store
        .approve_instruction(created.id, &changed.content_hash, None, "a-3")
        .await
        .unwrap();
    assert_eq!(
        received(&store, second, holder, epoch).await,
        owned(&[("style", "Be very terse.", InstructionScope::Project)])
    );

    assert_eq!(
        store
            .list_instructions(ORGANIZATION)
            .await
            .unwrap()
            .instructions
            .len(),
        2
    );
    store
        .delete_instruction(other.id, None, "d-1")
        .await
        .unwrap();
    assert!(matches!(
        store.get_instruction(other.id).await,
        Err(StorageError::InstructionNotFound)
    ));
    assert!(
        count(
            &pool,
            "SELECT count(*) FROM change_log WHERE table_name = 'instructions'"
        )
        .await
            >= 6
    );
    assert!(
        store
            .create_instruction(ORGANIZATION, &request("Bad Name", "x"), None, "c-3")
            .await
            .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_task_gets_its_blocks_by_name_the_most_specific_winning(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let elsewhere = repository(&store, project_id, "elsewhere").await;
    let agent_a = agent(&store, project_id, "a").await;
    let agent_b = agent(&store, project_id, "b").await;

    let style_org = approved(&store, "style", "org style").await;
    let style_project = approved(&store, "style", "project style").await;
    let tests_repository = approved(&store, "tests", "repository tests").await;
    let style_agent = approved(&store, "style", "agent style").await;
    for (id, assignment) in [
        (
            style_org,
            at(InstructionScope::Organization, ORGANIZATION.0),
        ),
        (style_project, at(InstructionScope::Project, project_id.0)),
        (
            tests_repository,
            at(InstructionScope::Repository, repository_id.0),
        ),
        (style_agent, at(InstructionScope::Agent, agent_a.agent_id.0)),
    ] {
        assign(&store, id, assignment).await.unwrap();
    }

    let task_a = task_in(&store, repository_id, "a").await;
    let epoch = claim(&store, task_a, agent_a).await;
    assert_eq!(
        received(&store, task_a, agent_a, epoch).await,
        owned(&[
            ("style", "agent style", InstructionScope::Agent),
            ("tests", "repository tests", InstructionScope::Repository),
        ])
    );
    let task_b = task_in(&store, repository_id, "b").await;
    let epoch = claim(&store, task_b, agent_b).await;
    assert_eq!(
        received(&store, task_b, agent_b, epoch).await,
        owned(&[
            ("style", "project style", InstructionScope::Project),
            ("tests", "repository tests", InstructionScope::Repository),
        ])
    );
    let task_c = task_in(&store, elsewhere, "c").await;
    let epoch = claim(&store, task_c, agent_b).await;
    assert_eq!(
        received(&store, task_c, agent_b, epoch).await,
        owned(&[("style", "project style", InstructionScope::Project)])
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn a_lower_block_of_a_locked_name_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;
    let security = approved(&store, "security", "Never push secrets.").await;
    assign(&store, security, locked_at_organization())
        .await
        .unwrap();
    let assigned_before = events(&pool, "io.magentos.instruction.assigned.v1").await;

    let lower = approved(&store, "security", "Whatever.").await;
    for assignment in [
        at(InstructionScope::Project, project_id.0),
        at(InstructionScope::Repository, repository_id.0),
        at(InstructionScope::Agent, holder.agent_id.0),
    ] {
        assert!(
            matches!(
                assign(&store, lower, assignment).await,
                Err(StorageError::InstructionLocked { ref name }) if name == "security"
            ),
            "{assignment:?}"
        );
    }
    assert!(
        store
            .list_instruction_assignments(lower)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        events(&pool, "io.magentos.instruction.assigned.v1").await,
        assigned_before
    );
    // Another name is not concerned.
    let style = approved(&store, "style", "Terse.").await;
    assign(&store, style, at(InstructionScope::Project, project_id.0))
        .await
        .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn locking_over_existing_redefinitions_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;
    let project_block = approved(&store, "security", "project").await;
    assign(
        &store,
        project_block,
        at(InstructionScope::Project, project_id.0),
    )
    .await
    .unwrap();

    let organization_block = approved(&store, "security", "organization").await;
    assert!(matches!(
        assign(&store, organization_block, locked_at_organization()).await,
        Err(StorageError::InstructionLocked { .. })
    ));
    // Without the lock it is accepted, and loses to the project's.
    assign(
        &store,
        organization_block,
        at(InstructionScope::Organization, ORGANIZATION.0),
    )
    .await
    .unwrap();
    let task_id = task_in(&store, repository_id, "t").await;
    let epoch = claim(&store, task_id, holder).await;
    assert_eq!(
        received(&store, task_id, holder, epoch).await,
        owned(&[("security", "project", InstructionScope::Project)])
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn unlocking_lets_a_lower_block_in(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let organization_block = approved(&store, "security", "organization").await;
    let project_block = approved(&store, "security", "project").await;
    let repository_block = approved(&store, "security", "repository").await;
    assign(&store, organization_block, locked_at_organization())
        .await
        .unwrap();
    assert!(
        assign(
            &store,
            project_block,
            at(InstructionScope::Project, project_id.0)
        )
        .await
        .is_err()
    );

    // Assigning again without the lock unlocks it.
    assign(
        &store,
        organization_block,
        at(InstructionScope::Organization, ORGANIZATION.0),
    )
    .await
    .unwrap();
    assert_eq!(
        store
            .list_instruction_assignments(organization_block)
            .await
            .unwrap(),
        [at(InstructionScope::Organization, ORGANIZATION.0)]
    );
    assign(
        &store,
        project_block,
        at(InstructionScope::Project, project_id.0),
    )
    .await
    .unwrap();

    // Taking it off the organisation works as well.
    store
        .unassign_instruction(
            project_block,
            InstructionScope::Project,
            project_id.0,
            None,
            "un-1",
        )
        .await
        .unwrap();
    assign(&store, organization_block, locked_at_organization())
        .await
        .unwrap();
    store
        .unassign_instruction(
            organization_block,
            InstructionScope::Organization,
            ORGANIZATION.0,
            None,
            "un-2",
        )
        .await
        .unwrap();
    assign(
        &store,
        repository_block,
        at(InstructionScope::Repository, repository_id.0),
    )
    .await
    .unwrap();
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn lock_and_lower_assignment_race_one_wins(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    for round in 0..8 {
        let name = format!("race{round}");
        let organization_block = approved(&store, &name, "organization").await;
        let project_block = approved(&store, &name, "project").await;
        let (locked, lower) = tokio::join!(
            assign(&store, organization_block, locked_at_organization()),
            assign(
                &store,
                project_block,
                at(InstructionScope::Project, project_id.0)
            ),
        );
        assert!(
            locked.is_ok() != lower.is_ok(),
            "round {round}: {locked:?} / {lower:?}"
        );
        let refused = if locked.is_ok() { lower } else { locked };
        assert!(matches!(
            refused,
            Err(StorageError::InstructionLocked { .. })
        ));
    }
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn one_block_per_name_at_a_node(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let first = approved(&store, "style", "one").await;
    let second = approved(&store, "style", "two").await;
    let here = at(InstructionScope::Project, project_id.0);
    assign(&store, first, here).await.unwrap();
    assert!(matches!(
        assign(&store, second, here).await,
        Err(StorageError::InstructionNameTakenAtScope { ref name }) if name == "style"
    ));
    let before = events(&pool, "io.magentos.instruction.assigned.v1").await;
    assign(&store, first, here).await.unwrap();
    assert_eq!(
        events(&pool, "io.magentos.instruction.assigned.v1").await,
        before,
        "assigning it again changes nothing"
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn locked_outside_the_organization_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let id = approved(&store, "style", "x").await;
    let locked_project = InstructionAssignment {
        scope: InstructionScope::Project,
        scope_id: project_id.0,
        locked: true,
    };
    assert!(matches!(
        assign(&store, id, locked_project).await,
        Err(StorageError::InvalidRequest(_))
    ));
    let constraint = sqlx::query(
        "INSERT INTO instruction_assignments (instruction_id, name, scope, scope_id, locked)
         VALUES ($1, 'style', 'project', $2, true)",
    )
    .bind(id)
    .bind(project_id.0)
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(
        constraint
            .to_string()
            .contains("instruction_assignments_lock_check")
    );
    // An organisation's assignment names the instruction's own organisation.
    assert!(
        assign(
            &store,
            id,
            at(InstructionScope::Organization, Uuid::new_v4())
        )
        .await
        .is_err()
    );
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn the_delivery_event_names_versions_and_hashes_never_text(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;
    let style = approved(&store, "style", "SECRET-LOOKING TEXT").await;
    assign(
        &store,
        style,
        at(InstructionScope::Organization, ORGANIZATION.0),
    )
    .await
    .unwrap();
    let task_id = task_in(&store, repository_id, "t").await;
    let epoch = claim(&store, task_id, holder).await;
    let delivered = store
        .task_instructions(task_id, holder, epoch)
        .await
        .unwrap();
    assert_eq!(
        delivered.rendered_bytes as usize,
        "## style\n\nSECRET-LOOKING TEXT\n\n".len()
    );
    let hash = delivered.instructions[0].content_hash.clone();
    store
        .task_instructions(task_id, holder, epoch)
        .await
        .unwrap();

    let payloads: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM events WHERE event_type = $1 AND aggregate_type = 'task'",
    )
    .bind(DELIVERED)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(payloads.len(), 1, "a retried read adds no event");
    assert_eq!(
        payloads[0],
        json!({
            "task_id": task_id.0,
            "lease_epoch": epoch,
            "instructions": [{
                "instruction_id": style,
                "name": "style",
                "version": 1,
                "content_hash": hash,
                "scope": "organization",
                "scope_id": ORGANIZATION.0,
            }],
        })
    );
    assert!(!payloads[0].to_string().contains("SECRET-LOOKING"));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn only_the_lease_holder_reads_them(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;
    let other = agent(&store, project_id, "b").await;
    let task_id = task_in(&store, repository_id, "t").await;
    let epoch = claim(&store, task_id, holder).await;
    assert!(
        store
            .task_instructions(task_id, holder, epoch + 1)
            .await
            .is_err()
    );
    assert!(
        store
            .task_instructions(task_id, other, epoch)
            .await
            .is_err()
    );
    store
        .task_instructions(task_id, holder, epoch)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE leases SET expires_at = now() - interval '1 second' WHERE resource_id = $1",
    )
    .bind(task_id.0)
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        store.task_instructions(task_id, holder, epoch).await,
        Err(StorageError::LeaseExpired)
    ));
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn too_large_is_refused(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;
    let big = "x".repeat(11_000);

    // At assignment: the chain of the node.
    let a = approved(&store, "a", &big).await;
    let b = approved(&store, "b", &big).await;
    let c = approved(&store, "c", &big).await;
    assign(
        &store,
        a,
        at(InstructionScope::Organization, ORGANIZATION.0),
    )
    .await
    .unwrap();
    assign(&store, b, at(InstructionScope::Project, project_id.0))
        .await
        .unwrap();
    assert!(matches!(
        assign(&store, c, at(InstructionScope::Project, project_id.0)).await,
        Err(StorageError::InstructionsTooLarge(_))
    ));
    assert!(
        store
            .list_instruction_assignments(c)
            .await
            .unwrap()
            .is_empty()
    );
    // A draft counts at assignment, as if it were approved.
    let draft = store
        .create_instruction(ORGANIZATION, &request("d", &big), None, "c-d")
        .await
        .unwrap();
    assert!(matches!(
        assign(
            &store,
            draft.id,
            at(InstructionScope::Project, project_id.0)
        )
        .await,
        Err(StorageError::InstructionsTooLarge(_))
    ));

    // On delivery: a repository's and an agent's that each fit their chain.
    store
        .unassign_instruction(b, InstructionScope::Project, project_id.0, None, "un-b")
        .await
        .unwrap();
    assign(&store, b, at(InstructionScope::Repository, repository_id.0))
        .await
        .unwrap();
    assign(&store, c, at(InstructionScope::Agent, holder.agent_id.0))
        .await
        .unwrap();
    let task_id = task_in(&store, repository_id, "t").await;
    let epoch = claim(&store, task_id, holder).await;
    assert!(matches!(
        store.task_instructions(task_id, holder, epoch).await,
        Err(StorageError::InstructionsTooLarge(_))
    ));
    assert_eq!(events(&pool, DELIVERED).await, 0);
}

#[sqlx::test(migrator = "magentos_storage::MIGRATOR")]
async fn effective_view_of_each_scope(pool: PgPool) {
    let store = store(&pool).await;
    let project_id = project(&store, "p").await;
    let repository_id = repository(&store, project_id, "r").await;
    let holder = agent(&store, project_id, "a").await;

    let security = approved(&store, "security", "s").await;
    let style_org = approved(&store, "style", "o").await;
    let style_repository = approved(&store, "style", "r").await;
    let tests_project = approved(&store, "tests", "p").await;
    let lint_agent = approved(&store, "lint", "a").await;
    assign(&store, security, locked_at_organization())
        .await
        .unwrap();
    assign(
        &store,
        style_org,
        at(InstructionScope::Organization, ORGANIZATION.0),
    )
    .await
    .unwrap();
    assign(
        &store,
        style_repository,
        at(InstructionScope::Repository, repository_id.0),
    )
    .await
    .unwrap();
    assign(
        &store,
        tests_project,
        at(InstructionScope::Project, project_id.0),
    )
    .await
    .unwrap();
    assign(
        &store,
        lint_agent,
        at(InstructionScope::Agent, holder.agent_id.0),
    )
    .await
    .unwrap();

    let view = |scope, scope_id| {
        let store = store.clone();
        async move {
            store
                .scope_instructions(scope, scope_id)
                .await
                .unwrap()
                .entries
                .into_iter()
                .map(|entry| {
                    (
                        entry.name,
                        entry.origin,
                        entry.replaces.map(|replaced| replaced.instruction_id),
                        entry.locked,
                    )
                })
                .collect::<Vec<_>>()
        }
    };
    use InstructionOrigin::{DefinedHere, Inherited};
    let s = |name: &str| name.to_owned();
    assert_eq!(
        view(InstructionScope::Organization, ORGANIZATION.0).await,
        [
            (s("security"), DefinedHere, None, true),
            (s("style"), DefinedHere, None, false),
        ]
    );
    assert_eq!(
        view(InstructionScope::Project, project_id.0).await,
        [
            (s("security"), Inherited, None, true),
            (s("style"), Inherited, None, false),
            (s("tests"), DefinedHere, None, false),
        ]
    );
    assert_eq!(
        view(InstructionScope::Repository, repository_id.0).await,
        [
            (s("security"), Inherited, None, true),
            (s("style"), DefinedHere, Some(style_org), false),
            (s("tests"), Inherited, None, false),
        ]
    );
    assert_eq!(
        view(InstructionScope::Agent, holder.agent_id.0).await,
        [
            (s("security"), Inherited, None, true),
            (s("style"), Inherited, None, false),
            (s("lint"), DefinedHere, None, false),
            (s("tests"), Inherited, None, false),
        ]
    );
    let gauge = store
        .scope_instructions(InstructionScope::Project, project_id.0)
        .await
        .unwrap();
    assert_eq!(
        gauge.rendered_bytes as usize,
        "## security\n\ns\n\n## style\n\no\n\n## tests\n\np\n\n".len()
    );
    assert_eq!(gauge.limit_bytes, 32 * 1024);
    assert!(matches!(
        store
            .scope_instructions(InstructionScope::Project, Uuid::new_v4())
            .await,
        Err(StorageError::ProjectNotFound)
    ));
}
